//! Live terminal application for `mms` (run with no subcommand in a TTY).
mod text;
mod ui;

use crate::{
    app,
    engine::{Engine, EngineCommand, EngineEvent, LiveData, PauseState, StartError},
    live::{
        text::Theme,
        ui::{Tab, UiState},
    },
    output,
};
use crossterm::{
    cursor::{Hide, Show},
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use mms_dispatch::{Suggestions, View};
use mms_domain::{Version, adapter::WallClock};
use mms_providers::{Catalog, SystemClock};
use mms_refresh::Subscriptions;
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

const POLL_INTERVAL: Duration = Duration::from_millis(100);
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
    let _ = execute!(stdout, Show, LeaveAlternateScreen);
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
        if let Err(err) = execute!(stdout, EnterAlternateScreen, Hide) {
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
            let _ = execute!(self.terminal.backend_mut(), Show, LeaveAlternateScreen);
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

fn empty_data() -> LiveData {
    LiveData {
        subscriptions: Subscriptions {
            version: Version::V1,
            revision: 0,
            subscriptions: Vec::new(),
        },
        schedule_view: View {
            readable: true,
            unsaved: false,
            zone: app::system_zone(),
            grace_minutes: 10,
            subscriptions: Vec::new(),
            unplanned: Vec::new(),
        },
        suggestions: Suggestions {
            waiting: Vec::new(),
            available: Vec::new(),
        },
        activity: None,
        notices: Vec::new(),
        pause: PauseState::Paused,
        zone: app::system_zone(),
    }
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    engine: &Engine,
    ui_rx: &Receiver<EngineEvent>,
    stop: &Arc<AtomicBool>,
    theme: Theme,
) -> io::Result<()> {
    let mut data = match ui_rx.recv_timeout(Duration::from_millis(200)) {
        Ok(EngineEvent::Data(initial)) => *initial,
        _ => empty_data(),
    };
    let mut ui = UiState::default();
    let mut note_until: Option<Instant> = None;
    let mut rung_notices: HashSet<u64> = HashSet::new();

    if ring_for_new_notices(&data, &mut rung_notices) {
        ring_bell();
    }

    let mut dirty = true;
    let mut last_time_key: Option<i64> = None;

    while !stop.load(Ordering::SeqCst) {
        let mut disconnected = false;
        loop {
            match ui_rx.try_recv() {
                Ok(EngineEvent::Data(next)) => {
                    data = *next;
                    if ring_for_new_notices(&data, &mut rung_notices) {
                        ring_bell();
                    }
                    dirty = true;
                }
                Ok(EngineEvent::Note(note)) => {
                    ui.note = Some(note);
                    note_until = Some(Instant::now() + NOTE_DURATION);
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
            terminal.draw(|frame| ui::draw(frame, &data, &mut ui, now, theme))?;
            last_time_key = Some(time_key);
            dirty = false;
        }

        match event::poll(POLL_INTERVAL) {
            Ok(true) => match event::read() {
                Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => {
                    if handle_key(key, &data, &mut ui, engine, &mut dirty) {
                        break;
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

fn ring_for_new_notices(data: &LiveData, rung: &mut HashSet<u64>) -> bool {
    let mut ring = false;
    for notice in &data.notices {
        if rung.insert(notice.number) {
            ring = true;
        }
    }
    ring
}

fn ring_bell() {
    let mut stdout = io::stdout();
    let _ = stdout.write_all(b"\x07");
    let _ = stdout.flush();
}

/// Handles a single pressed key. Returns `true` when the app should quit.
fn handle_key(
    key: KeyEvent,
    data: &LiveData,
    ui: &mut UiState,
    engine: &Engine,
    dirty: &mut bool,
) -> bool {
    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c' | 'C'))
    {
        return true;
    }

    if ui.show_help {
        match key.code {
            KeyCode::Char('q') => return true,
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Enter => {
                ui.show_help = false;
                *dirty = true;
            }
            _ => {}
        }
        return false;
    }

    match key.code {
        KeyCode::Char('q') => return true,
        KeyCode::Char('?') => {
            ui.show_help = true;
            *dirty = true;
        }
        KeyCode::Char('1') => {
            if ui.tab != Tab::Overview {
                ui.tab = Tab::Overview;
                *dirty = true;
            }
        }
        KeyCode::Char('2') => {
            if ui.tab != Tab::Schedule {
                ui.tab = Tab::Schedule;
                *dirty = true;
            }
        }
        KeyCode::Char('3') => {
            if ui.tab != Tab::Activity {
                ui.tab = Tab::Activity;
                *dirty = true;
            }
        }
        KeyCode::Tab => {
            ui.tab = ui.tab.next();
            *dirty = true;
        }
        KeyCode::BackTab => {
            ui.tab = ui.tab.prev();
            *dirty = true;
        }
        KeyCode::Up | KeyCode::Char('k') => {
            ui.scroll_by(-1);
            *dirty = true;
        }
        KeyCode::Down | KeyCode::Char('j') => {
            ui.scroll_by(1);
            *dirty = true;
        }
        KeyCode::PageUp => {
            let step = i32::from((ui.page_height / 2).max(1));
            ui.scroll_by(-step);
            *dirty = true;
        }
        KeyCode::PageDown => {
            let step = i32::from((ui.page_height / 2).max(1));
            ui.scroll_by(step);
            *dirty = true;
        }
        KeyCode::Home => {
            ui.scroll_top();
            *dirty = true;
        }
        KeyCode::End => {
            ui.scroll_bottom();
            *dirty = true;
        }
        KeyCode::Char('r') => {
            engine.send(EngineCommand::RefreshAll);
        }
        KeyCode::Char('p') => {
            engine.send(EngineCommand::TogglePause);
        }
        KeyCode::Char('d') if !data.notices.is_empty() => {
            engine.send(EngineCommand::DismissOldestNotice);
        }
        _ => {}
    }
    false
}
