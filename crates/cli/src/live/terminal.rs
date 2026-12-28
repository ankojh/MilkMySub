use super::{
    empty_data, handle_engine_event, handle_key_event, handle_paste,
    text::Theme,
    ui::{self, Tab, UiState},
};
use crate::{
    app,
    engine::{Engine, EngineCommand, EngineEvent, StartError},
    output,
};
use crossterm::{
    cursor::{Hide, Show},
    event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{
        Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode,
        enable_raw_mode,
    },
};
use mms_domain::adapter::WallClock;
use mms_providers::{Catalog, SystemClock};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{
    collections::HashSet,
    io::{self, IsTerminal, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

const POLL_INTERVAL: Duration = Duration::from_millis(80);
const NOTE_DURATION: Duration = Duration::from_secs(4);

/// Starts the live engine, opens the alternate-screen terminal UI, and runs
/// until the user quits or a termination signal arrives.
pub fn run() -> i32 {
    let (engine, ui_rx) = match Engine::open() {
        Ok(pair) => pair,
        Err(StartError::AlreadyRunning) => {
            output::write_stderr("MilkMySub is already running in another window or terminal.\n");
            return 1;
        }
        Err(StartError::Unavailable(reason)) => {
            app::report_unavailable(reason);
            return 1;
        }
        Err(StartError::ThreadFailed(err)) => {
            output::write_stderr(&format!("Couldn't start MilkMySub live view: {err}\n"));
            return 1;
        }
    };

    let stop = Arc::new(AtomicBool::new(false));
    install_signal_handler(stop.clone());

    let terminal_active = Arc::new(AtomicBool::new(false));
    install_panic_hook(terminal_active.clone(), engine.catalog());

    // The UI only needs the command sender. A terminal read can get stuck
    // even inside a timed poll, so keep ownership of shutdown off this thread.
    let commands = engine.commands();
    let (finished, ui_done) = mpsc::channel();
    let signal = stop.clone();
    let shutdown = match thread::Builder::new()
        .name("mms-shutdown".into())
        .spawn(move || supervise(engine, ui_done, signal))
    {
        Ok(handle) => handle,
        Err(err) => {
            output::write_stderr(&format!("Couldn't start shutdown monitor: {err}\n"));
            return 1;
        }
    };

    let mut guard = match TerminalGuard::enter(terminal_active) {
        Ok(guard) => guard,
        Err(err) => {
            drop(finished);
            let _ = shutdown.join();
            if !terminal_connected() {
                return 0;
            }
            output::write_stderr(&format!("Couldn't open terminal screen: {err}\n"));
            return 1;
        }
    };

    let theme = Theme::from_env();
    let loop_result = run_loop(&mut guard.terminal, &commands, &ui_rx, &stop, theme);
    drop(finished);
    let _ = shutdown.join();

    if !terminal_connected() || guard.terminal.show_cursor().is_err() {
        // Ratatui's Drop retries showing a hidden cursor and prints failures
        // to stderr. Both descriptors may now be dead. We are exiting.
        if io::stdin().is_terminal() {
            let _ = disable_raw_mode();
        }
        std::mem::forget(guard);
        return 0;
    }
    guard.restore();

    if let Err(err) = loop_result {
        output::write_stderr(&format!("Terminal display error: {err}\n"));
        return 1;
    }
    0
}

fn terminal_connected() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

fn supervise(mut engine: Engine, ui_done: Receiver<()>, stop: Arc<AtomicBool>) {
    // A disconnected channel means the UI has left its loop. Only give the
    // loop a deadline, never the worker finishing a write or child cleanup.
    while let Err(RecvTimeoutError::Timeout) = ui_done.recv_timeout(Duration::from_millis(250)) {
        if stop.load(Ordering::SeqCst) || !terminal_connected() {
            stop.store(true, Ordering::SeqCst);
            let _ = ui_done.recv_timeout(Duration::from_millis(400));
            break;
        }
    }
    engine.stop();
    // Crossterm 0.29 can spin on EOF inside poll. If the UI still hasn't
    // dropped its sender, exit without touching any terminal locks.
    if matches!(ui_done.try_recv(), Err(TryRecvError::Empty)) {
        std::process::exit(0);
    }
}

fn install_signal_handler(stop: Arc<AtomicBool>) {
    // With `ctrlc`'s `termination` feature this catches SIGINT, SIGTERM and
    // SIGHUP, letting the main loop exit cleanly instead of aborting.
    let _ = ctrlc::set_handler(move || {
        stop.store(true, Ordering::SeqCst);
    });
}

fn install_panic_hook(terminal_active: Arc<AtomicBool>, catalog: Arc<Catalog>) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if terminal_active.swap(false, Ordering::SeqCst) {
            restore_terminal_best_effort();
        }
        catalog.shut_down();
        previous(info);
    }));
}

fn restore_terminal_best_effort() {
    if !terminal_connected() {
        return;
    }
    let mut stdout = io::stdout();
    let _ = execute!(stdout, DisableBracketedPaste, Show, LeaveAlternateScreen);
    let _ = disable_raw_mode();
    let _ = stdout.flush();
}

struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<io::Stdout>>,
    active: Arc<AtomicBool>,
}

impl TerminalGuard {
    fn enter(active: Arc<AtomicBool>) -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        // Terminal::clear asks the terminal for its cursor position, which
        // can itself block in poll. The alternate screen needs no saved cursor.
        if let Err(err) = execute!(
            stdout,
            EnterAlternateScreen,
            EnableBracketedPaste,
            Hide,
            Clear(ClearType::All)
        ) {
            restore_terminal_best_effort();
            return Err(err);
        }
        active.store(true, Ordering::SeqCst);
        let backend = CrosstermBackend::new(stdout);
        match Terminal::new(backend) {
            Ok(terminal) => Ok(Self { terminal, active }),
            Err(err) => {
                if active.swap(false, Ordering::SeqCst) {
                    restore_terminal_best_effort();
                }
                Err(err)
            }
        }
    }

    fn restore(&mut self) {
        if self.active.swap(false, Ordering::SeqCst) {
            let _ = execute!(
                self.terminal.backend_mut(),
                DisableBracketedPaste,
                LeaveAlternateScreen
            );
            let _ = disable_raw_mode();
            let _ = self.terminal.backend_mut().flush();
        }
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    commands: &Sender<EngineCommand>,
    ui_rx: &Receiver<EngineEvent>,
    stop: &Arc<AtomicBool>,
    theme: Theme,
) -> io::Result<()> {
    let mut data = empty_data();
    let mut ui = UiState::default();
    let mut initialized = false;
    let mut note_until: Option<Instant> = None;
    let mut rung_notices: HashSet<u64> = HashSet::new();
    let mut dirty = true;
    let mut last_time_key: Option<i64> = None;

    while !stop.load(Ordering::SeqCst) {
        let mut disconnected = false;
        loop {
            match ui_rx.try_recv() {
                Ok(event) => {
                    if !initialized && let EngineEvent::Data(first) = &event {
                        initialized = true;
                        if first.setup.needs_first_start() {
                            ui.tab = Tab::Settings;
                            for cmd in ui.settings.start_first_start() {
                                let _ = commands.send(cmd);
                            }
                        }
                    }
                    let mut cmds = Vec::new();
                    let mut new_note = None;
                    let mut ring = false;
                    handle_engine_event(
                        event,
                        &mut data,
                        &mut ui,
                        &mut rung_notices,
                        &mut cmds,
                        &mut new_note,
                        &mut ring,
                    );
                    for cmd in cmds {
                        let _ = commands.send(cmd);
                    }
                    if let Some(note) = new_note {
                        ui.note = Some(note);
                        note_until = Some(Instant::now() + NOTE_DURATION);
                    }
                    if ring {
                        ring_bell();
                    }
                    dirty = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if disconnected {
            break;
        }

        if let Some(cmd) = ui.schedule.poll_preview() {
            let _ = commands.send(cmd);
            dirty = true;
        }

        if let Some(deadline) = note_until
            && Instant::now() >= deadline
        {
            ui.note = None;
            note_until = None;
            dirty = true;
        }

        let now = SystemClock.now();
        let time_key = if ui::has_live_seconds(&data, ui.tab, now) {
            now.value().unix_timestamp()
        } else {
            now.value().unix_timestamp() / 60
        };
        if last_time_key != Some(time_key) {
            dirty = true;
        }

        if dirty {
            terminal.draw(|frame| {
                if initialized {
                    ui::draw(frame, &data, &mut ui, now, theme);
                } else {
                    frame.render_widget(
                        ratatui::widgets::Paragraph::new("MilkMySub  Reading..."),
                        frame.area(),
                    );
                }
            })?;
            last_time_key = Some(time_key);
            dirty = false;
        }

        match event::poll(POLL_INTERVAL) {
            Ok(true) => match event::read() {
                Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => {
                    if !initialized && !matches!(key.code, KeyCode::Char('q' | 'c')) {
                        continue;
                    }
                    // A press may arrive before the resize notification.
                    if ui.tab == Tab::Queue
                        && key.code == KeyCode::Char('a')
                        && terminal.size()? != terminal.get_frame().area().as_size()
                    {
                        ui.queue.reset_review();
                        dirty = true;
                    }
                    let mut cmds = Vec::new();
                    let mut new_note = None;
                    if ui.note.take().is_some() {
                        dirty = true;
                    }
                    let should_quit =
                        handle_key_event(key, &data, &mut ui, &mut cmds, &mut new_note, &mut dirty);
                    for cmd in cmds {
                        let _ = commands.send(cmd);
                    }
                    if let Some(note) = new_note {
                        ui.note = Some(note);
                        note_until = Some(Instant::now() + NOTE_DURATION);
                        dirty = true;
                    }
                    if should_quit {
                        break;
                    }
                }
                Ok(Event::Paste(raw)) => {
                    if handle_paste(&raw, &mut ui) {
                        dirty = true;
                    }
                }
                Ok(Event::Resize(_, _)) => {
                    ui.queue.reset_review();
                    dirty = true;
                }
                Ok(_) => {}
                Err(_) => break,
            },
            Ok(false) => {}
            Err(_) => break,
        }
    }

    Ok(())
}

fn ring_bell() {
    let mut stdout = io::stdout();
    let _ = stdout.write_all(b"\x07");
    let _ = stdout.flush();
}
