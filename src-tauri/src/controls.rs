use super::*;
use serde::Deserialize;
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};

#[derive(Serialize, Clone, Copy)]
pub struct Status {
    paused: bool,
    saved: bool,
    close_to_tray: bool,
    can_hide: bool,
    login: Option<bool>,
    failed: bool,
    revision: u64,
}

impl Status {
    pub fn paused(self) -> bool {
        self.paused
    }

    fn label(self) -> &'static str {
        if !self.saved {
            "Paused this session only · Check storage"
        } else if self.paused {
            "Scheduling paused"
        } else {
            "Automatic sending unavailable"
        }
    }
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Pause,
    Resume,
    Login(bool),
    CloseToTray(bool),
}

type Login = Box<dyn Fn(Option<bool>) -> Option<bool> + Send + Sync>;

pub struct Controls {
    ledger: Ledger,
    status: Mutex<Status>,
    login: Login,
}

impl Controls {
    pub fn new(ledger: Ledger, can_hide: bool, login: Login) -> Self {
        let (preferences, hide) = {
            let db = ledger.lock().unwrap_or_else(|e| e.into_inner());
            let store = db.as_ref().ok();
            (
                store.and_then(|s| s.preferences().ok()),
                store.and_then(|s| s.close_to_tray().ok()),
            )
        };
        let status = Status {
            paused: !preferences.as_ref().is_some_and(|p| p.scheduling),
            saved: preferences.is_some(),
            close_to_tray: can_hide && hide.unwrap_or(false),
            can_hide,
            login: login(None),
            failed: false,
            revision: 0,
        };
        Self {
            ledger,
            status: Mutex::new(status),
            login,
        }
    }

    pub fn current(&self) -> Status {
        *self.status.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tray_failed(&self) -> Status {
        let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
        status.can_hide = false;
        status.close_to_tray = false;
        status.revision += 1;
        *status
    }

    fn change(&self, action: Action) -> Status {
        let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
        status.failed = false;
        status.revision += 1;
        match action {
            Action::Pause | Action::Resume => {
                let pause = matches!(action, Action::Pause);
                let mut ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
                status.saved = ledger.as_mut().ok().is_some_and(|store| {
                    let Ok(mut p) = store.preferences() else {
                        return false;
                    };
                    p.scheduling = !pause;
                    store.set_preferences(&p).is_ok()
                });
                // Failed writes must never authorize a start, even if the
                // previous durable preference allowed scheduling.
                status.paused = pause || !status.saved;
            }
            Action::Login(enable) => {
                let result = (self.login)(Some(enable));
                status.failed = result != Some(enable);
                status.login = result.or_else(|| (self.login)(None));
            }
            Action::CloseToTray(enable) => {
                let mut ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
                if status.can_hide
                    && ledger
                        .as_mut()
                        .ok()
                        .is_some_and(|s| s.set_close_to_tray(enable).is_ok())
                {
                    status.close_to_tray = enable;
                } else {
                    status.failed = true;
                }
            }
        }
        *status
    }
}

#[tauri::command]
pub fn desktop_status(controls: State<'_, Controls>) -> Status {
    controls.current()
}

#[tauri::command]
pub fn desktop_action<R: Runtime>(app: AppHandle<R>, action: Action) -> Status {
    let mut status = app.state::<Controls>().change(action);
    if let Some(label) = app.try_state::<MenuItem<R>>()
        && label.set_text(status.label()).is_err()
    {
        status = app.state::<Controls>().tray_failed();
        open(&app);
    }
    let _ = app.emit("desktop-status", status);
    schedule::wake(&app);
    status
}

#[tauri::command]
pub fn quit<R: Runtime>(app: AppHandle<R>) {
    app.exit(0);
}

pub fn open<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn tray<R: Runtime>(app: &App<R>) -> tauri::Result<MenuItem<R>> {
    let item = |id, text| MenuItem::with_id(app, id, text, true, None::<&str>);
    let status = MenuItem::new(app, "MilkMySub", false, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &item("open", "Open")?,
            &item("refresh", "Refresh")?,
            &item("pause", "Pause")?,
            &item("resume", "Resume")?,
            &item("quit", "Quit")?,
        ],
    )?;
    let mut builder = TrayIconBuilder::with_id("desktop")
        .menu(&menu)
        .tooltip("MilkMySub")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => open(app),
            "refresh" => drop(app.state::<Arc<Refresher>>().resume()),
            "pause" | "resume" => {
                let action = if event.id.as_ref() == "pause" {
                    Action::Pause
                } else {
                    Action::Resume
                };
                if !desktop_action(app.clone(), action).saved {
                    open(app);
                }
            }
            "quit" => quit(app.clone()),
            _ => (),
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(status)
}

pub fn install(app: &App) {
    // libappindicator panics on first use when neither runtime is installed.
    #[cfg(target_os = "linux")]
    let available = ["libayatana-appindicator3.so.1", "libappindicator3.so.1"]
        .iter()
        // SAFETY: these are the same system libraries loaded by tray-icon.
        .find_map(|name| unsafe { libloading::Library::new(*name).ok() });
    #[cfg(target_os = "linux")]
    let supported = available.is_some();
    #[cfg(not(target_os = "linux"))]
    let supported = true;
    let label = if supported && app.default_window_icon().is_some() {
        tray(app).ok()
    } else {
        None
    };
    let path = std::env::current_exe().ok();
    #[cfg(target_os = "linux")]
    let path = app.env().appimage.map(PathBuf::from).or(path);
    let login = Box::new(move |change| login::registration(path.as_deref()?, change));
    let controls = Controls::new(
        app.state::<Ledger>().inner().clone(),
        label.is_some() && !cfg!(target_os = "linux"),
        login,
    );
    if let Some(label) = label {
        if label.set_text(controls.current().label()).is_err() {
            controls.tray_failed();
        }
        app.manage(label);
    }
    app.manage(controls);
}

pub fn hide_on_close<R: Runtime>(window: &tauri::Window<R>) -> bool {
    window
        .try_state::<Controls>()
        .is_some_and(|c| c.current().close_to_tray)
        && window.app_handle().tray_by_id("desktop").is_some()
        && window.hide().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mms_scheduler::decide::Pause;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn fake() -> Login {
        let registered = AtomicBool::new(false);
        Box::new(move |change| {
            if let Some(enabled) = change {
                registered.store(enabled, Ordering::Relaxed);
            }
            Some(registered.load(Ordering::Relaxed))
        })
    }

    #[test]
    fn consent_removal_restart_and_tray_fallback() {
        let home = tempfile::tempdir().unwrap();
        let launch = |tray| {
            let ledger = Arc::new(Mutex::new(Ok(Store::open(home.path()).unwrap())));
            Controls::new(ledger, tray, fake())
        };
        let service = launch(true);
        assert_eq!(service.current().login, Some(false));
        assert!(!service.current().close_to_tray);
        assert_eq!(service.change(Action::Login(true)).login, Some(true));
        assert_eq!(service.change(Action::Login(false)).login, Some(false));
        assert!(service.change(Action::CloseToTray(true)).close_to_tray);
        assert!(!service.change(Action::Resume).paused);
        assert!(service.change(Action::Pause).saved);
        assert!(!service.tray_failed().close_to_tray);
        drop(service);
        let restarted = launch(true).current();
        assert!(restarted.paused && restarted.close_to_tray);
        let fallback = launch(false);
        assert!(!fallback.current().close_to_tray);
        assert!(fallback.change(Action::CloseToTray(true)).failed);
        assert!(!fallback.current().close_to_tray);
    }

    #[test]
    fn failed_writes_hold_the_pause_and_report_registration_failures() {
        let home = tempfile::tempdir().unwrap();
        let ledger = Arc::new(Mutex::new(Ok(Store::open(home.path()).unwrap())));
        let service = Controls::new(
            ledger.clone(),
            true,
            Box::new(|change| change.is_none().then_some(false)),
        );
        assert!(!service.change(Action::Resume).paused);
        *ledger.lock().unwrap() = Err(Unavailable::DiskFull);
        for action in [Action::Pause, Action::Resume] {
            let state = service.change(action);
            assert!(state.paused && !state.saved);
            assert!(state.label().contains("session only"));
        }
        assert!(service.change(Action::Login(true)).failed);
        assert_eq!(service.current().login, Some(false));
        assert!(service.change(Action::CloseToTray(true)).failed);

        // The database still says "on", but the pause of this session counts.
        *ledger.lock().unwrap() = Ok(Store::open(home.path()).unwrap());
        let on = ledger.lock().unwrap().as_ref().unwrap().preferences();
        let on = on.unwrap().scheduling;
        assert!(on && service.current().paused);
        let pause = Pause::combined(Some(service.current().paused), Some(!on));
        assert_eq!(pause, Pause::combined(Some(true), Some(true)));
    }
}
