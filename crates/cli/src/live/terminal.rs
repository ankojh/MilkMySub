use super::{
    empty_data, handle_engine_event, handle_key_event, handle_paste,
    text::Theme,
    ui::{self, Tab, UiState},
};
use crate::{
    app,
    engine::{Engine, EngineEvent, StartError},
    output,
};
use crossterm::{
    cursor::{Hide, Show},
    event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use mms_domain::adapter::WallClock;
use mms_providers::{Catalog, SystemClock};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{
    collections::HashSet,
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

const POLL_INTERVAL: Duration = Duration::from_millis(80);
const NOTE_DURATION: Duration = Duration::from_secs(4);

/// Starts the live engine, opens the alternate-screen terminal UI, and runs
/// until the user quits or a termination signal arrives.
pub fn run() -> i32 {
    let (mut engine, ui_rx) = match Engine::open() {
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

    let mut guard = match TerminalGuard::enter(terminal_active.clone()) {
        Ok(guard) => guard,
        Err(err) => {
            engine.stop();
            output::write_stderr(&format!("Couldn't open terminal screen: {err}\n"));
            return 1;
        }
    };

    let theme = Theme::from_env();
    let loop_result = run_loop(&mut guard.terminal, &engine, &ui_rx, &stop, theme);

    // Stop the engine and child provider CLIs before restoring the terminal so
    // the shell prompt never returns while background work is still running.
    engine.stop();
    guard.restore();

    if let Err(err) = loop_result {
        output::write_stderr(&format!("Terminal display error: {err}\n"));
        return 1;
    }
    0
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
        if let Err(err) = execute!(stdout, EnterAlternateScreen, EnableBracketedPaste, Hide) {
            let _ = disable_raw_mode();
            return Err(err);
        }
        active.store(true, Ordering::SeqCst);
        let backend = CrosstermBackend::new(stdout);
        match Terminal::new(backend) {
            Ok(mut terminal) => {
                let _ = terminal.clear();
                Ok(Self { terminal, active })
            }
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
                Show,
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
    engine: &Engine,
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
                                engine.send(cmd);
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
                        engine.send(cmd);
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
            engine.send(cmd);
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
                    let mut cmds = Vec::new();
                    let mut new_note = None;
                    if ui.note.take().is_some() {
                        dirty = true;
                    }
                    let should_quit =
                        handle_key_event(key, &data, &mut ui, &mut cmds, &mut new_note, &mut dirty);
                    for cmd in cmds {
                        engine.send(cmd);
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
