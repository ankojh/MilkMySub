#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod controls;
mod login;
mod queue;
mod schedule;
mod setup;

use mms_domain::{
    ProviderId, UtcInstant,
    adapter::{Adapter, AdapterError, Inspection},
};
use mms_providers::{
    Answer, Catalog, Change, Checked, Claude, Codex, Listed, NoLimits, OpenCode, Refused, Search,
    Setup, StatusLine, SystemClock,
};
use mms_refresh::{Ledger, Refresher, Subscriptions};
use mms_storage::{Instance, Store, Unavailable};
use serde::Serialize;
use setup::{Connections, Outside};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{App, AppHandle, Builder, Emitter, Manager, RunEvent, Runtime, State};
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

#[tauri::command]
fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Null means the store is open. Otherwise the UI explains how to recover.
#[tauri::command]
fn storage_status(ledger: State<'_, Ledger>) -> Option<Unavailable> {
    match &*ledger.lock().unwrap_or_else(|e| e.into_inner()) {
        Ok(_) => None,
        Err(reason) => Some(*reason),
    }
}

/// Everything that is known about the checked providers, without waiting. The
/// event `subscriptions` carries the same after each change.
#[tauri::command]
fn subscriptions(refresher: State<'_, Arc<Refresher>>) -> Subscriptions {
    refresher.subscriptions()
}

/// Reads a provider again that a check has switched on. Sends no prompt.
#[tauri::command]
async fn refresh_subscription(
    provider: ProviderId,
    refresher: State<'_, Arc<Refresher>>,
) -> Result<Subscriptions, ()> {
    let refresher = refresher.inner().clone();
    let work = move || {
        if let Some(pending) = refresher.refresh(provider) {
            pending.wait();
        }
        refresher.subscriptions()
    };
    let done = tauri::async_runtime::spawn_blocking(work).await;
    done.map_err(|_| ())
}

/// Why a check has no answer.
#[derive(Default, Serialize)]
struct NotRead {
    /// The provider said not to ask before.
    again_at: Option<UtcInstant>,
}

/// Runs a check through the refresher, so the window and later readings share
/// one result. An answer connects the provider.
async fn check<P: Send + 'static>(
    refresher: &Arc<Refresher>,
    connections: &Arc<Connections>,
    provider: ProviderId,
    read: impl FnOnce() -> Checked<P> + Send + 'static,
    problem: fn(&P) -> Option<AdapterError>,
) -> Result<Checked<P>, NotRead> {
    let (refresher, connections) = (refresher.clone(), connections.clone());
    let read = move || {
        let checked = read();
        let reading = match &checked.answer {
            Answer::NoCli(_) => Err(AdapterError::IncompatibleCli),
            Answer::Failed(error) => Err(*error),
            Answer::Read {
                snapshot,
                limits_problem,
            } => Ok(Inspection {
                snapshot: (**snapshot).clone(),
                problem: limits_problem.as_ref().and_then(problem),
            }),
        };
        (checked, reading)
    };
    let work = move || {
        let checked = refresher.check(provider, read);
        connections.checked(provider);
        checked
    };
    let done = tauri::async_runtime::spawn_blocking(work).await;
    done.map_err(|_| NotRead::default())?
        .map_err(|at| NotRead { again_at: Some(at) })
}

/// Reads the sign-in, plan and limits for automatic and manual checks. Sends no prompt.
#[tauri::command]
async fn codex_account(
    codex: State<'_, Arc<Codex>>,
    refresher: State<'_, Arc<Refresher>>,
    connections: State<'_, Arc<Connections>>,
) -> Result<Checked<AdapterError>, NotRead> {
    let codex = codex.inner().clone();
    let read = move || codex.check();
    let problem = |error: &AdapterError| Some(*error);
    check(&refresher, &connections, ProviderId::Codex, read, problem).await
}

/// Reads the sign-in and limits. Sends no prompt.
#[tauri::command]
async fn claude_account(
    claude: State<'_, Arc<Claude>>,
    refresher: State<'_, Arc<Refresher>>,
    connections: State<'_, Arc<Connections>>,
) -> Result<Checked<NoLimits>, NotRead> {
    let claude = claude.inner().clone();
    let read = move || claude.check();
    let problem = |reason: &NoLimits| match reason {
        NoLimits::Unavailable => Some(AdapterError::UnavailableField),
        _ => None,
    };
    check(
        &refresher,
        &connections,
        ProviderId::ClaudeCode,
        read,
        problem,
    )
    .await
}

/// Reads which providers are set up in OpenCode. Sends no prompt.
#[tauri::command]
async fn open_code_account(
    open_code: State<'_, Arc<OpenCode>>,
    refresher: State<'_, Arc<Refresher>>,
    connections: State<'_, Arc<Connections>>,
) -> Result<Checked<Listed>, NotRead> {
    let open_code = open_code.inner().clone();
    let read = move || open_code.check();
    check(&refresher, &connections, ProviderId::OpenCode, read, |_| {
        None
    })
    .await
}

/// The preview: what the settings hold, and what each change would leave.
#[tauri::command]
async fn claude_status_line(claude: State<'_, Arc<Claude>>) -> Result<Setup, ()> {
    let claude = claude.inner().clone();
    let look = move || claude.status_line().look();
    let done = tauri::async_runtime::spawn_blocking(look).await;
    done.map_err(|_| ())
}

/// Changes only the status line in Claude Code's user settings, and only when
/// they are still the ones with the ID `shown`.
#[tauri::command]
async fn change_claude_status_line(
    change: Change,
    shown: Uuid,
    claude: State<'_, Arc<Claude>>,
) -> Result<Setup, Refused> {
    let claude = claude.inner().clone();
    let work = move || claude.status_line().change(change, shown);
    let done = tauri::async_runtime::spawn_blocking(work).await;
    done.unwrap_or(Err(Refused::Failed))
}

/// Needs the state of `open_ledger`. Reads the providers that the user has
/// connected, and no other.
fn manage_providers<R: Runtime>(
    app: &App<R>,
    search: Search,
    status_line: StatusLine,
    outside: Outside,
) -> Arc<Catalog> {
    let catalog = Arc::new(Catalog::new(search));
    app.manage(catalog.clone());
    let clock = Arc::new(SystemClock);
    let codex = Arc::new(Codex::new(catalog.clone(), clock.clone()).with_scheduled_starts());
    app.manage(codex);
    let claude =
        Arc::new(Claude::new(catalog.clone(), clock.clone(), status_line).with_scheduled_starts());
    app.manage(claude);
    let open_code = Arc::new(OpenCode::new(catalog.clone(), clock.clone()));
    app.manage(open_code);

    let ledger = app.state::<Ledger>().inner().clone();
    let window = app.handle().clone();
    let publish = move |changed| {
        // Without a window nobody has to know.
        let _ = window.emit("subscriptions", changed);
        schedule::wake(&window);
    };
    let refresher = Refresher::new(adapters(app), ledger.clone(), clock, publish);
    app.manage(refresher.clone());
    let connections = Connections::new(catalog.clone(), refresher, ledger, outside);
    connections.resume();
    app.manage(Arc::new(connections));
    catalog
}

/// The same ones for reading and for sending.
fn adapters<R: Runtime>(app: &App<R>) -> Vec<(ProviderId, Arc<dyn Adapter>)> {
    vec![
        (
            ProviderId::Codex,
            app.state::<Arc<Codex>>().inner().clone() as Arc<dyn Adapter>,
        ),
        (
            ProviderId::ClaudeCode,
            app.state::<Arc<Claude>>().inner().clone(),
        ),
        (
            ProviderId::OpenCode,
            app.state::<Arc<OpenCode>>().inner().clone(),
        ),
    ]
}

fn outside(app: AppHandle) -> Outside {
    let pick = move |provider| {
        let name = match provider {
            ProviderId::Codex => "Codex",
            ProviderId::ClaudeCode => "Claude Code",
            ProviderId::OpenCode => "OpenCode",
        };
        let mut picker = app.dialog().file();
        picker = picker.set_title(format!("Find {name} on this computer"));
        if let Some(window) = app.get_webview_window("main") {
            picker = picker.set_parent(&window);
        }
        picker.blocking_pick_file()?.into_path().ok()
    };
    Outside {
        pick: Box::new(pick),
        browse: Box::new(|address| open::that_detached(address).is_ok()),
    }
}

struct Stop(std::sync::mpsc::Sender<()>);

/// Keep receiving focus requests even when periodic reads are suspended.
fn keep_fresh<R: Runtime>(app: AppHandle<R>, instance: Instance) {
    let (stop, stopped) = std::sync::mpsc::channel();
    app.manage(Stop(stop));
    app.manage(instance);
    std::thread::spawn(move || {
        let mut ticks = 0;
        while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
            stopped.recv_timeout(Duration::from_millis(500))
        {
            if app.state::<Instance>().requested() {
                controls::open(&app);
            }
            ticks += 1;
            if ticks < 10 {
                continue;
            }
            ticks = 0;
            app.state::<Arc<mms_dispatch::Schedules>>().retry_disables();
            let active = app.get_webview_window("main").is_some_and(|window| {
                window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(true)
            });
            drop(app.state::<Arc<Refresher>>().tick(active));
        }
    });
}

/// Never fails: the window must open to explain an unavailable store.
fn open_ledger<R: Runtime>(app: &App<R>, data_dir: tauri::Result<PathBuf>) {
    let opened = data_dir
        .map_err(|_| Unavailable::Inaccessible)
        .and_then(|dir| Ok(Store::open(&dir)?));
    let ledger = opened.map(|mut store| {
        // Expired samples are harmless. The next launch retries the cleanup.
        let _ = store.cleanup_now();
        store
    });
    app.manage::<Ledger>(Arc::new(Mutex::new(ledger)));
}

fn configure<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder.invoke_handler(tauri::generate_handler![
        controls::desktop_status,
        controls::desktop_action,
        controls::quit,
        app_version,
        storage_status,
        subscriptions,
        refresh_subscription,
        codex_account,
        claude_account,
        open_code_account,
        claude_status_line,
        change_claude_status_line,
        setup::setup_state,
        setup::finish_setup,
        setup::disconnect_provider,
        setup::provider_installations,
        setup::choose_installation,
        setup::locate_installation,
        setup::open_install_page,
        schedule::schedules,
        schedule::suggestions,
        schedule::time_zones,
        schedule::preview_schedule,
        schedule::save_schedule,
        schedule::enable_schedule,
        schedule::disable_schedule,
        schedule::skip_request,
        activity::activity,
        activity::notices,
        activity::dismiss_notice,
        activity::reminder_choices,
        activity::choose_reminders,
        activity::try_notification,
        activity::keep_history,
        activity::clear_history,
        activity::report,
        activity::save_report,
        queue::queue,
        queue::switch_queue,
        queue::set_queue_limits,
        queue::add_queue_task,
        queue::edit_queue_task,
        queue::replace_queue_input,
        queue::preview_queue_task,
        queue::read_queue_result,
        queue::approve_queue_task,
        queue::change_queue_task
    ])
}

// Expand once so macOS test builds embed a single Info.plist.
fn context<R: Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

fn main() {
    // Resolve ownership before Tauri can open a second window or touch SQLite.
    let instance = match dirs::cache_dir()
        .map(|dir| Instance::acquire(&dir.join("com.ankojh.milkmysub")))
    {
        Some(Ok(None)) => return,
        Some(Ok(Some(owner))) => owner,
        _ => {
            rfd::MessageDialog::new()
                .set_title("MilkMySub")
                .set_description("Couldn’t check for a running copy. Check free space and write access to your user cache, then reopen MilkMySub.")
                .show();
            return;
        }
    };
    configure(Builder::default())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && controls::hide_on_close(window)
            {
                api.prevent_close();
            }
        })
        // For the host only. The window has no permission to use them.
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .setup(move |app| {
            open_ledger(app, app.path().app_data_dir());
            // Without a folder the status line cannot be set up.
            let data_dir = app.path().app_data_dir().unwrap_or_default();
            #[cfg(target_os = "linux")]
            let moves = app.env().appimage.is_some();
            #[cfg(not(target_os = "linux"))]
            let moves = false;
            let status_line = StatusLine::system(&data_dir, moves);
            let outside = outside(app.handle().clone());
            manage_providers(app, Search::system(), status_line, outside);
            controls::install(app);
            schedule::manage(app, schedule::zone);
            let desktop = Arc::new(activity::Desktop(app.handle().clone()));
            activity::manage(app, desktop, activity::save_as(app.handle().clone()));
            queue::manage(
                app,
                queue::signals(app),
                queue::pick_file(app.handle().clone()),
                dirs::home_dir(),
            );
            activity::start(app);
            schedule::start(app, schedule::zone, schedule::plans(app));
            queue::start(app);
            keep_fresh(app.handle().clone(), instance);
            Ok(())
        })
        .build(context())
        .expect("could not start MilkMySub")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let RunEvent::Reopen { .. } = event {
                controls::open(app);
            }
            if let RunEvent::Exit = event {
                let _ = app.state::<Stop>().0.send(());
                // First, so that nothing starts any more. The next line then
                // ends every CLI that still runs.
                schedule::stop(app);
                app.state::<Arc<Catalog>>().shut_down();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::Path,
        time::{Duration, Instant},
    };
    use tauri::{
        Listener, WebviewWindow,
        test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder},
    };

    /// Never `StatusLine::system`: that is this computer's own Claude Code.
    fn status_line(home: &Path) -> StatusLine {
        let helper = home.join("milkmysub-status-line");
        let (settings, managed) = (home.join(".claude"), home.join("managed"));
        StatusLine::new(&settings, &managed, Some(&helper), &home.join("data"))
    }

    /// The picker returns `picked`, and no browser opens.
    fn no_dialogs(picked: Option<PathBuf>) -> Outside {
        Outside {
            pick: Box::new(move |_| picked.clone()),
            browse: Box::new(|address| address.contains("claude")),
        }
    }

    /// No test shows a notification on this computer.
    struct NoService;

    impl mms_dispatch::Notifier for NoService {
        fn access(&self) -> mms_dispatch::Access {
            mms_dispatch::Access::NoService
        }
        fn ask(&self) {}
        fn show(&self, _: &str, _: &str) -> bool {
            false
        }
    }

    /// The app with everything it uses under `home`.
    fn launch_in(
        home: &Path,
        picked: Option<PathBuf>,
    ) -> (App<MockRuntime>, WebviewWindow<MockRuntime>, Arc<Catalog>) {
        launch_with(home, picked, queue::signals)
    }

    fn launch_with(
        home: &Path,
        picked: Option<PathBuf>,
        signals: fn(&App<MockRuntime>) -> mms_dispatch::Signals,
    ) -> (App<MockRuntime>, WebviewWindow<MockRuntime>, Arc<Catalog>) {
        let app = configure(mock_builder()).build(context()).unwrap();
        open_ledger(&app, Ok(home.join("app")));
        let search = Search::in_home(home);
        let catalog = manage_providers(&app, search, status_line(home), no_dialogs(picked));
        schedule::manage(&app, || Some("UTC".into()));
        let file = home.join("report.txt");
        activity::manage(
            &app,
            Arc::new(NoService),
            Box::new(move || Some(file.clone())),
        );
        let input = home.join("input.txt");
        let pick = move || Some(input.clone());
        queue::manage(&app, signals(&app), Box::new(pick), Some(home.into()));
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        (app, window, catalog)
    }

    fn launch(data_dir: tauri::Result<PathBuf>) -> (App<MockRuntime>, WebviewWindow<MockRuntime>) {
        let app = configure(mock_builder()).build(context()).unwrap();
        open_ledger(&app, data_dir);
        let nowhere = Path::new("");
        let search = Search::in_home(nowhere);
        manage_providers(&app, search, status_line(nowhere), no_dialogs(None));
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        (app, window)
    }

    fn invoke(
        window: &WebviewWindow<MockRuntime>,
        cmd: &str,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, serde_json::Value> {
        get_ipc_response(
            window,
            tauri::webview::InvokeRequest {
                cmd: cmd.into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: "http://127.0.0.1:1420".parse().unwrap(),
                body: tauri::ipc::InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.into(),
            },
        )
        .map(|body| body.deserialize().unwrap())
    }

    #[test]
    fn local_webview_can_read_version_but_cannot_run_commands() {
        let dir = tempfile::tempdir().unwrap();
        let (_app, window) = launch(Ok(dir.path().into()));
        let empty = serde_json::json!({});
        assert_eq!(
            invoke(&window, "app_version", empty.clone()).unwrap(),
            app_version()
        );
        assert!(invoke(&window, "storage_status", empty).unwrap().is_null());
        for cmd in ["execute", "plugin:shell|execute", "plugin:shell|spawn"] {
            let body = serde_json::json!({"program":"echo", "args":["probe"]});
            assert!(invoke(&window, cmd, body).is_err());
        }
    }

    /// The window opens and reports `reason`, and no store exists to send from.
    fn assert_blocked(data_dir: tauri::Result<PathBuf>, reason: &str) {
        let (app, window) = launch(data_dir);
        for (cmd, expected) in [("storage_status", reason), ("app_version", app_version())] {
            assert_eq!(
                invoke(&window, cmd, serde_json::json!({})).unwrap(),
                expected
            );
        }
        assert!(app.state::<Ledger>().lock().unwrap().is_err());
    }

    #[test]
    fn unavailable_store_still_opens_the_window_and_keeps_the_file() {
        let dir = tempfile::tempdir().unwrap();
        drop(Store::open(dir.path()).unwrap());
        let file = dir.path().join("storage/usage.sqlite3");
        let original = fs::read(&file).unwrap();

        let other = rusqlite::Connection::open(&file).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert_blocked(Ok(dir.path().into()), "locked");
        other.execute_batch("ROLLBACK").unwrap();
        assert_eq!(fs::read(&file).unwrap(), original);

        other.pragma_update(None, "user_version", 999).unwrap();
        drop(other);
        let newer = fs::read(&file).unwrap();
        assert_blocked(Ok(dir.path().into()), "newer_version");
        assert_eq!(fs::read(&file).unwrap(), newer);

        let damaged = vec![b'x'; 4096];
        fs::write(&file, &damaged).unwrap();
        assert_blocked(Ok(dir.path().into()), "damaged");
        assert_eq!(fs::read(&file).unwrap(), damaged);

        // A file where the data folder should be, then no folder at all.
        assert_blocked(Ok(file), "inaccessible");
        assert_blocked(Err(tauri::Error::UnknownPath), "inaccessible");
    }

    #[test]
    fn failed_cleanup_does_not_stop_the_app() {
        let dir = tempfile::tempdir().unwrap();
        drop(Store::open(dir.path()).unwrap());
        let file = dir.path().join("storage/usage.sqlite3");
        rusqlite::Connection::open(&file)
            .unwrap()
            .execute_batch("DROP TABLE observations")
            .unwrap();
        assert!(Store::open(dir.path()).unwrap().cleanup_now().is_err());
        let (_app, window) = launch(Ok(dir.path().into()));
        let status = invoke(&window, "storage_status", serde_json::json!({}));
        assert!(status.unwrap().is_null());
    }

    #[test]
    fn only_known_names_are_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let (_app, window) = launch(Ok(dir.path().into()));
        let codex = serde_json::json!({ "provider": "codex" });
        let found = invoke(&window, "provider_installations", codex);
        assert_eq!(found.unwrap(), serde_json::json!([]));
        for name in ["Codex", "sh", "/bin/sh", "codex --help", ""] {
            for cmd in [
                "provider_installations",
                "locate_installation",
                "disconnect_provider",
            ] {
                let body = serde_json::json!({ "provider": name });
                assert!(invoke(&window, cmd, body).is_err());
            }
            let body = serde_json::json!({ "provider": "codex", "installation": name });
            assert!(invoke(&window, "choose_installation", body).is_err());
        }
        // The window names a page and never an address.
        let open = |page| {
            let body = serde_json::json!({ "page": page });
            invoke(&window, "open_install_page", body)
        };
        assert!(open("claude_code").unwrap().is_null());
        let address = open("codex").unwrap_err();
        assert!(address.as_str().unwrap().starts_with("https://"));
        assert!(
            !open("https://example.com")
                .unwrap_err()
                .to_string()
                .starts_with("\"https")
        );
    }

    #[test]
    fn a_missing_cli_is_an_answer_and_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let (_app, window) = launch(Ok(dir.path().into()));
        let checked = invoke(&window, "codex_account", serde_json::json!({})).unwrap();
        assert_eq!(checked["answer"]["no_cli"], "missing");
        assert_eq!(checked["limits"]["evidence"], "untested");
        let checked = invoke(&window, "open_code_account", serde_json::json!({})).unwrap();
        assert_eq!(checked["answer"]["no_cli"], "missing");
    }

    #[test]
    fn claude_settings_change_only_as_previewed() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        fs::write(home.join("milkmysub-status-line"), "").unwrap();
        let (_app, window, _) = launch_in(home, None);
        let empty = serde_json::json!({});
        let checked = invoke(&window, "claude_account", empty.clone()).unwrap();
        assert_eq!(checked["answer"]["no_cli"], "missing");
        let setup = invoke(&window, "claude_status_line", empty).unwrap();
        assert_eq!(setup["installed"], "no");
        // Looking and checking leave no trace.
        assert!(!home.join(".claude").exists() && !home.join("data").exists());

        let change = |body| invoke(&window, "change_claude_status_line", body);
        let other = "00000000-0000-4000-8000-000000000000";
        let outdated = change(serde_json::json!({ "change": "add", "shown": other }));
        assert_eq!(outdated.unwrap_err(), "outdated");
        for body in [
            serde_json::json!({ "change": "add" }),
            serde_json::json!({ "change": "add", "shown": "x" }),
            serde_json::json!({ "change": "run", "shown": setup["shown"] }),
        ] {
            assert!(change(body).is_err());
        }
        assert!(!home.join(".claude").exists());
        // On Windows a folder with special characters needs a manual setup.
        if setup["can_add"] == true {
            let body = serde_json::json!({ "change": "add", "shown": setup["shown"] });
            assert_eq!(change(body).unwrap()["installed"], "yes");
            assert!(home.join(".claude/settings.json").is_file());
        }
    }

    /// Built by `cargo test --workspace` with the providers crate.
    fn install_fake_codex(home: &Path) -> PathBuf {
        install_fake(&home.join(".local/bin"))
    }

    fn install_fake(bin: &Path) -> PathBuf {
        let suffix = std::env::consts::EXE_SUFFIX;
        let fake = std::env::current_exe()
            .unwrap()
            .ancestors()
            .map(|folder| folder.join(format!("mms-fake-cli{suffix}")))
            .find(|file| file.is_file())
            .expect("run this test with cargo test --workspace");
        fs::create_dir_all(bin).unwrap();
        let cli = bin.join(format!("codex{suffix}"));
        fs::copy(fake, &cli).unwrap();
        cli
    }

    /// What the fake Codex answers from now on.
    fn sign_in(cli: &Path, email: &str) {
        let signed_in = serde_json::json!({
            "account": {
                "type": "chatgpt", "email": email,
                "planType": "plus", "workspaceName": null,
            },
            "requiresOpenaiAuth": true,
            "userId": "user-private",
            "workspaceRouting": { "chatgptAccountId": "acct-private" },
        });
        let limits = serde_json::json!({
            "accountId": "acct-private",
            "rateLimits": {
                "limitId": "codex", "limitName": null, "secondary": null, "credits": null,
                "primary": { "usedPercent": 25, "windowDurationMins": 300, "resetsAt": null },
            },
        });
        let answer = |result| serde_json::json!([[{ "id": "$id", "result": result }]]);
        let script = serde_json::json!([{
            "account/read": answer(signed_in), "account/rateLimits/read": answer(limits),
        }]);
        fs::write(cli.with_extension("server"), script.to_string()).unwrap();
    }

    #[test]
    fn a_check_switches_refreshes_on_and_every_window_reads_the_same() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        sign_in(&cli, "someone@example.com");
        let (_app, window, _) = launch_in(home.path(), None);
        let (sink, events) = std::sync::mpsc::channel::<serde_json::Value>();
        window.listen("subscriptions", move |event| {
            let _ = sink.send(serde_json::from_str(event.payload()).unwrap());
        });
        // Events are published on another thread, possibly after the answer.
        let published = |answer: &serde_json::Value| {
            let limit = std::time::Duration::from_secs(10);
            loop {
                let event = events.recv_timeout(limit).expect("no event in time");
                if event["revision"].as_u64() >= answer["revision"].as_u64() {
                    return event;
                }
            }
        };
        let ask = |cmd, body| invoke(&window, cmd, body);
        let empty = serde_json::json!({});
        let codex = serde_json::json!({ "provider": "codex" });

        // Before the check nothing runs, also not for a refresh.
        for (cmd, body) in [("subscriptions", &empty), ("refresh_subscription", &codex)] {
            let known = ask(cmd, body.clone()).unwrap();
            assert_eq!(known["subscriptions"], serde_json::json!([]));
        }
        assert!(!cli.with_extension("ran").exists());
        for provider in ["Codex", "sh", ""] {
            let body = serde_json::json!({ "provider": provider });
            assert!(ask("refresh_subscription", body).is_err());
        }

        let checked = ask("codex_account", empty.clone()).unwrap();
        let known = ask("subscriptions", empty.clone()).unwrap();
        let shown = &known["subscriptions"][0];
        assert_eq!(shown["snapshot"], checked["answer"]["read"]["snapshot"]);
        assert_eq!(shown["problem"], serde_json::Value::Null);
        assert_eq!(published(&known), known);

        let served = || fs::read(cli.with_extension("served")).unwrap().len();
        assert_eq!(served(), 1);
        let again = ask("refresh_subscription", codex).unwrap();
        assert_eq!(served(), 2);
        assert!(again["revision"].as_u64() > known["revision"].as_u64());
        assert_eq!(published(&again), again);

        // Both readings are saved, without anything private.
        let file = home.path().join("app/storage/usage.sqlite3");
        let db = rusqlite::Connection::open(&file).unwrap();
        let count = "SELECT count(*) FROM observations";
        let samples: i64 = db.query_row(count, [], |row| row.get(0)).unwrap();
        assert_eq!(samples, 2);
        let saved = String::from_utf8_lossy(&fs::read(file).unwrap()).into_owned();
        assert!(!saved.contains("private") && !saved.contains("someone@"));
    }

    /// A zone in which it is past this hour now, and by how many minutes.
    fn zone_at(hour: i64) -> (String, u16) {
        let now = std::time::SystemTime::now();
        let now = now.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() / 60;
        let mut behind = ((now / 60 % 24) as i64 - hour).rem_euclid(24);
        if behind > 12 {
            behind -= 24;
        }
        (format!("Etc/GMT{behind:+}"), (now % 60) as u16)
    }

    /// Everything that the schedule screen asks for, as shipped.
    #[test]
    fn the_schedule_screen_runs_no_cli_and_requires_complete_limits() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        sign_in(&cli, "someone@example.com");
        let server = cli.with_extension("server");
        let unused = fs::read_to_string(&server).unwrap();
        let unused = unused.replace("\"usedPercent\":25", "\"usedPercent\":0");
        fs::write(&server, unused).unwrap();
        // The version whose five-hour rule is known.
        fs::write(cli.with_extension("mode"), "codex-cli 0.180.0\n").unwrap();
        let (app, window, _) = launch_in(home.path(), None);
        invoke(&window, "codex_account", serde_json::json!({})).unwrap();
        schedule::start(&app, || Some("UTC".into()), schedule::plans(&app));

        let trace = || {
            let read = |kind| fs::read(cli.with_extension(kind)).unwrap();
            (read("ran"), read("served"))
        };
        let before = trace();
        let ask = |cmd, args| invoke(&window, cmd, args);
        let zones = ask("time_zones", serde_json::json!({})).unwrap();
        let zones = zones.as_array().unwrap();
        assert!(zones.contains(&serde_json::json!("Europe/Berlin")));

        let view = ask("schedules", serde_json::json!({})).unwrap();
        assert_eq!(
            (&view["readable"], &view["zone"]),
            (&true.into(), &"UTC".into())
        );
        let subscription = &view["subscriptions"][0];
        assert_eq!(subscription["saved"], serde_json::Value::Null);
        let pool = subscription["pool"].clone();
        let mut form = subscription["form"].clone();
        assert_eq!(form["zone"], "UTC");
        // Work is long over there today, and midnight is hours away. So the first
        // day is always a whole workday ahead.
        form["zone"] = zone_at(20).0.into();
        form["active_minutes"] = "180".into();
        form["reminder"] = true.into();

        let args = serde_json::json!({ "pool": pool, "form": form });
        let shown = ask("preview_schedule", args).unwrap();
        assert_eq!(shown["days"].as_array().unwrap().len(), 7);
        assert_eq!(shown["days"][0]["request"]["time"], "07:00");
        assert!(shown["check"]["permission"].is_null());
        let locked = &shown["check"]["limitation"][0]["reason"];
        assert!(locked.is_string());

        let mut wrong = form.clone();
        wrong["message"] = "".into();
        let args = serde_json::json!({ "pool": pool, "revision": 0, "form": wrong });
        let refused = ask("save_schedule", args).unwrap_err();
        assert_eq!(refused["problems"][0]["field"], "message");

        let args = serde_json::json!({ "pool": pool, "revision": 0, "form": form });
        let view = ask("save_schedule", args.clone()).unwrap();
        assert_eq!(ask("save_schedule", args), Err("outdated".into()));
        let saved = &view["subscriptions"][0]["saved"];
        assert_eq!(saved["enabled"], false);
        let (revision, first) = (&saved["revision"], &saved["next"]["request"]["at"]);
        let args = serde_json::json!({ "pool": pool, "revision": revision, "first": first });
        let refused = ask("enable_schedule", args).unwrap_err();
        assert_eq!(&refused["not_possible"][0]["reason"], locked);

        let day = &saved["next"]["work_date"];
        let args = serde_json::json!({ "pool": pool, "revision": revision, "workDate": day });
        let view = ask("skip_request", args).unwrap();
        assert_eq!(&view["subscriptions"][0]["saved"]["skipped"], day);
        let args = serde_json::json!({ "pool": null });
        let view = ask("disable_schedule", args).unwrap();
        assert_eq!(view["unsaved"], false);
        assert_eq!(trace(), before);
        schedule::stop(app.handle());
    }

    #[test]
    fn a_suggestion_runs_no_cli_and_names_no_account() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        sign_in(&cli, "someone@example.com");
        let server = cli.with_extension("server");
        let used = fs::read_to_string(&server).unwrap();
        fs::write(
            &server,
            used.replace("\"usedPercent\":25", "\"usedPercent\":100"),
        )
        .unwrap();
        let (_app, window, _) = launch_in(home.path(), None);
        invoke(&window, "codex_account", serde_json::json!({})).unwrap();
        let trace = || {
            let read = |kind| fs::read(cli.with_extension(kind)).unwrap();
            (read("ran"), read("served"))
        };
        let before = trace();
        let mut shown = invoke(&window, "suggestions", serde_json::json!({})).unwrap();
        assert!(shown["waiting"][0]["until"].take().is_string());
        let expected = serde_json::json!({
            "waiting": [{ "provider": "codex", "reset": null, "until": null }],
            "available": [],
        });
        assert_eq!(shown, expected);
        assert_eq!(trace(), before);
    }

    #[test]
    fn the_queue_is_off_takes_no_path_from_the_window_and_runs_no_cli() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        sign_in(&cli, "someone@example.com");
        let (_app, window, _) = launch_in(home.path(), None);
        invoke(&window, "codex_account", serde_json::json!({})).unwrap();
        let trace = || {
            let read = |kind| fs::read(cli.with_extension(kind)).unwrap();
            (read("ran"), read("served"))
        };
        let before = trace();
        let ask = |cmd, args| invoke(&window, cmd, args);
        let view = ask("queue", serde_json::json!({})).unwrap();
        assert_eq!(view["on"], false);
        assert_eq!(view["tasks"], serde_json::json!([]));
        let mut form = serde_json::json!({
            "kind": "review_diff", "provider": "codex",
            "pool": view["accounts"][0]["pool"], "minutes": "10",
        });
        let add =
            |form: &serde_json::Value| ask("add_queue_task", serde_json::json!({ "form": form }));
        // Resuming scheduled starts is not consent for the queue.
        Store::open(&home.path().join("app"))
            .unwrap()
            .set_preferences(&mms_storage::Preferences {
                scheduling: true,
                retention_days: 30,
            })
            .unwrap();
        assert!(add(&form).unwrap_err()["not_possible"].is_array());

        ask("switch_queue", serde_json::json!({ "on": true })).unwrap();
        let input = home.path().join("input.txt");
        let own = home.path().join("notes/plan.md");
        fs::write(&input, format!("synthetic words in {}", own.display())).unwrap();
        form["path"] = "/etc/hosts".into();
        assert!(add(&form).is_err(), "a path from the window");
        form.as_object_mut().unwrap().remove("path");
        let view = add(&form).unwrap();
        let task = &view["tasks"][0];
        assert_eq!(
            (&task["approved"], &view["first"]),
            (&false.into(), &().into())
        );
        let id = serde_json::json!({ "id": task["id"] });
        let shown = ask("preview_queue_task", id).unwrap();
        let text = shown["text"].as_str().unwrap();
        // Where the home folder is not a usual one, the slash before it stays.
        assert!(text.ends_with("[private path]") && text.contains("synthetic words in "));
        assert!(!text.contains("plan.md") && !text.contains(home.path().to_str().unwrap()));
        let args = serde_json::json!({ "id": task["id"], "digest": shown["digest"] });
        let view = ask("approve_queue_task", args).unwrap();
        assert_eq!(view["tasks"][0]["approved"], true);
        // The lock, the idle signal and the cost limit all stop it.
        assert!(view["first"].is_null());
        assert!(view["tasks"][0]["blocked"].as_array().unwrap().len() >= 3);
        assert_eq!(trace(), before);
    }

    /// As shipped, with an approved task, the queue and scheduling switched on, a
    /// user who is away, and even a CLI with a limit for one task.
    #[test]
    fn an_approved_task_runs_no_cli_while_tasks_are_locked() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        sign_in(&cli, "someone@example.com");
        fs::write(cli.with_extension("mode"), "codex-cli 0.180.0\n").unwrap();
        let (app, window, _) = launch_with(home.path(), None, |app| mms_dispatch::Signals {
            idle: Box::new(|| Some(Duration::from_secs(24 * 60 * 60))),
            bounded: |_| true,
            ..queue::signals(app)
        });
        let ask = |cmd, args| invoke(&window, cmd, args);
        ask("codex_account", serde_json::json!({})).unwrap();
        let ledger = app.state::<Ledger>().inner().clone();
        let quiet = Box::new(|_| Some(false));
        app.manage(controls::Controls::new(ledger, false, quiet));
        let resume = serde_json::json!({ "action": "resume" });
        ask("desktop_action", resume).unwrap();
        schedule::start(&app, || Some("UTC".into()), schedule::plans(&app));
        queue::start(&app);

        let view = ask("switch_queue", serde_json::json!({ "on": true })).unwrap();
        fs::write(home.path().join("input.txt"), "synthetic words").unwrap();
        let form = serde_json::json!({
            "kind": "review_diff", "provider": "codex",
            "pool": view["accounts"][0]["pool"], "minutes": "1",
        });
        let trace = || {
            let read = |kind| fs::read(cli.with_extension(kind)).unwrap();
            (read("ran"), read("served"))
        };
        let before = trace();
        let view = ask("add_queue_task", serde_json::json!({ "form": form })).unwrap();
        let id = &view["tasks"][0]["id"];
        let shown = ask("preview_queue_task", serde_json::json!({ "id": id })).unwrap();
        let args = serde_json::json!({ "id": id, "digest": shown["digest"] });
        let view = ask("approve_queue_task", args).unwrap();
        let task = &view["tasks"][0];
        assert_eq!(
            (&task["approved"], &view["on"]),
            (&true.into(), &true.into())
        );
        let blocked = task["blocked"].as_array().unwrap();
        let locked = "This app is not cleared to run tasks with this provider.";
        assert!(blocked.iter().any(|why| why["reason"] == locked));
        // This look finds nothing that is worth waiting for.
        app.state::<Arc<mms_dispatch::Dispatcher>>().tick();
        let host = app.state::<Arc<queue::Host>>();
        assert_eq!(host.runner.get().unwrap().tick(), None);
        assert!(ask("read_queue_result", serde_json::json!({ "id": id })).is_err());
        schedule::stop(app.handle());
        assert_eq!(trace(), before);
        let db = rusqlite::Connection::open(home.path().join("app/storage/usage.sqlite3"));
        let count = "SELECT count(*) FROM attempts";
        let attempts: i64 = db.unwrap().query_row(count, [], |row| row.get(0)).unwrap();
        assert_eq!(attempts, 0);
    }

    /// Everything as shipped, with a start that is due and scheduling on.
    #[test]
    fn a_due_start_with_missing_billing_and_limits_is_blocked() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        sign_in(&cli, "someone@example.com");
        let server = cli.with_extension("server");
        let unused = fs::read_to_string(&server).unwrap();
        let unused = unused.replace("\"usedPercent\":25", "\"usedPercent\":0");
        fs::write(&server, unused).unwrap();
        // The version whose five-hour rule is known, so that a start is planned.
        fs::write(cli.with_extension("mode"), "codex-cli 0.180.0\n").unwrap();
        let (app, window, _) = launch_in(home.path(), None);
        invoke(&window, "codex_account", serde_json::json!({})).unwrap();
        let ledger = app.state::<Ledger>().inner().clone();
        let quiet = Box::new(|_| Some(false));
        app.manage(controls::Controls::new(ledger.clone(), false, quiet));
        let resume = serde_json::json!({ "action": "resume" });
        invoke(&window, "desktop_action", resume).unwrap();

        let (zone, past) = zone_at(6);
        let known = app.state::<Arc<Refresher>>().subscriptions().subscriptions;
        let snapshot = known[0].snapshot.as_ref().unwrap();
        let pool = snapshot.confirmed_pool(0).unwrap();
        let schedule = mms_domain::Schedule {
            revision: 1,
            zone: zone.clone(),
            weekdays: 0b111_1111,
            start_minute: 10 * 60,
            end_minute: 18 * 60,
        };
        {
            let mut ledger = ledger.lock().unwrap();
            let store = ledger.as_mut().unwrap();
            store
                .save_schedule(pool, &schedule, Some("synthetic"))
                .unwrap();
        }
        let due = mms_dispatch::Setup {
            provider: ProviderId::Codex,
            pool,
            schedule,
            breaks: vec![],
            days_off: vec![],
            start: mms_scheduler::Start::Manual {
                minute: 6 * 60 + past - 1,
            },
            active_minutes: None,
            reserve: mms_scheduler::decide::Reserve::new(10).unwrap(),
        };

        let (sink, events) = std::sync::mpsc::channel::<serde_json::Value>();
        app.listen("scheduler", move |event| {
            let _ = sink.send(serde_json::from_str(event.payload()).unwrap());
        });
        schedule::start(
            &app,
            move || Some(zone.clone()),
            move |_, _| vec![due.clone()],
        );
        let blocked = loop {
            let event = events.recv_timeout(Duration::from_secs(10));
            let mut event = event.expect("no event in time");
            if let Some(blocked) = event["change"].get_mut("blocked") {
                break blocked.take();
            }
        };
        assert!(blocked["permission"].is_null());
        assert!(
            blocked["reasons"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!("paid_usage_unknown"))
        );
        schedule::stop(app.handle());
        app.state::<Arc<mms_dispatch::Dispatcher>>().settle();
        assert!(!cli.with_extension("sent").exists());
        let db = rusqlite::Connection::open(home.path().join("app/storage/usage.sqlite3"));
        let count = "SELECT count(*) FROM attempts";
        let attempts: i64 = db.unwrap().query_row(count, [], |row| row.get(0)).unwrap();
        assert_eq!(attempts, 1);
    }

    /// Everything as shipped, so nothing can be sent.
    #[test]
    fn a_reminder_reaches_the_window_and_runs_no_cli() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        sign_in(&cli, "someone@example.com");
        let (app, window, _) = launch_in(home.path(), None);
        let ask = |cmd, args| invoke(&window, cmd, args);
        let empty = serde_json::json!({});
        ask("codex_account", empty.clone()).unwrap();
        let trace = || {
            let read = |kind| fs::read(cli.with_extension(kind)).unwrap();
            (read("ran"), read("served"))
        };
        let before = trace();

        let view = ask("schedules", empty.clone()).unwrap();
        let subscription = &view["subscriptions"][0];
        let mut form = subscription["form"].clone();
        // The first message was due a minute ago.
        let (zone, past) = zone_at(6);
        let due = 6 * 60 + past - 1;
        form["zone"] = zone.into();
        form["start"] = "10:00".into();
        form["weekdays"] = vec![true; 7].into();
        form["request"] = format!("{:02}:{:02}", due / 60, due % 60).into();
        form["reminder"] = true.into();
        let args = serde_json::json!({ "pool": subscription["pool"], "revision": 0, "form": form });
        ask("save_schedule", args).unwrap();

        let (sink, events) = std::sync::mpsc::channel();
        window.listen("reminders", move |event| {
            let _ = sink.send(event.payload().to_owned());
        });
        activity::start(&app);
        let event = events.recv_timeout(Duration::from_secs(10));
        assert_eq!(event.expect("no event in time"), "null");
        let notices = ask("notices", empty.clone()).unwrap();
        assert_eq!(notices.as_array().unwrap().len(), 1);
        assert_eq!(
            (&notices[0]["event"], &notices[0]["handed"]),
            (&"start".into(), &false.into())
        );
        let number = serde_json::json!({ "number": notices[0]["number"] });
        let left = ask("dismiss_notice", number).unwrap();
        assert_eq!(left, serde_json::json!([]));

        let all = serde_json::json!({
            "provider": null, "outcome": null, "from": null, "until": null,
        });
        let read = |filter| {
            ask(
                "activity",
                serde_json::json!({ "filter": filter, "limit": 50 }),
            )
        };
        let nothing = serde_json::json!({ "rows": [], "more": false });
        assert_eq!(read(all.clone()).unwrap(), nothing);
        for (name, wrong) in [
            ("provider", "sh"),
            ("outcome", "Accepted"),
            ("from", "yesterday"),
            ("sql", "1"),
        ] {
            let mut filter = all.clone();
            filter[name] = wrong.into();
            assert!(read(filter).is_err(), "{name}");
        }
        assert_eq!(trace(), before);
        schedule::stop(app.handle());
    }

    #[test]
    fn the_saved_report_is_the_one_that_was_shown() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        sign_in(&cli, "someone@example.com");
        let (_app, window, _) = launch_in(home.path(), None);
        let ask = |cmd| invoke(&window, cmd, serde_json::json!({}));
        ask("codex_account").unwrap();
        let file = home.path().join("report.txt");
        // Nobody has seen one yet.
        assert!(ask("save_report").is_err());
        assert!(!file.exists());

        let shown = ask("report").unwrap();
        // A later change is not in the file.
        let codex = serde_json::json!({ "provider": "codex" });
        invoke(&window, "disconnect_provider", codex).unwrap();
        assert_eq!(ask("save_report").unwrap(), true);
        let shown = shown.as_str().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), shown);
        assert_ne!(ask("report").unwrap(), shown);
        assert!(shown.contains("Notifications: "));
        let path = home.path().to_str().unwrap();
        for private in ["private", "someone", "example", path] {
            assert!(!shown.contains(private), "{private}");
        }

        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(ask("save_report").is_err());
    }

    #[test]
    fn reminder_and_history_settings_are_checked_and_kept() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        sign_in(&cli, "someone@example.com");
        let (_app, window, _) = launch_in(home.path(), None);
        let empty = serde_json::json!({});
        let ask = |cmd, args| invoke(&window, cmd, args);
        let choices = ask("reminder_choices", empty.clone()).unwrap();
        assert_eq!(
            choices,
            serde_json::json!({
                "quiet": null, "details": false, "retention_days": 30, "access": "no_service",
            })
        );
        assert_eq!(ask("try_notification", empty.clone()).unwrap(), false);
        for quiet in [["22:00", "22:00"], ["22:00", "25:00"], ["", "07:00"]] {
            let chosen = serde_json::json!({ "quiet": quiet, "details": true });
            let args = serde_json::json!({ "chosen": chosen });
            assert!(ask("choose_reminders", args).is_err());
        }
        assert_eq!(ask("reminder_choices", empty.clone()).unwrap(), choices);
        let chosen = serde_json::json!({ "quiet": ["22:00", "07:00"], "details": true });
        ask("choose_reminders", serde_json::json!({ "chosen": chosen })).unwrap();
        let days = |days: i64| ask("keep_history", serde_json::json!({ "days": days }));
        assert!(days(-1).is_err());
        assert_eq!(days(90).unwrap(), true);

        ask("codex_account", empty.clone()).unwrap();
        let file = home.path().join("app/storage/usage.sqlite3");
        let db = rusqlite::Connection::open(file).unwrap();
        let samples = || -> i64 {
            let count = "SELECT count(*) FROM observations";
            db.query_row(count, [], |row| row.get(0)).unwrap()
        };
        assert_eq!(samples(), 1);
        assert_eq!(ask("clear_history", empty.clone()).unwrap(), true);
        assert_eq!(samples(), 0);
        // Clearing asks for nothing else to be set up again.
        let state = ask("setup_state", empty.clone()).unwrap();
        assert_eq!(state["connections"][0]["connected"], true);

        let (_app, window, _) = launch_in(home.path(), None);
        let kept = invoke(&window, "reminder_choices", empty).unwrap();
        assert_eq!(
            kept,
            serde_json::json!({
                "quiet": ["22:00", "07:00"], "details": true, "retention_days": 90,
                "access": "no_service",
            })
        );
    }

    #[test]
    fn a_connection_lasts_until_the_user_ends_it() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let cli = install_fake_codex(home);
        sign_in(&cli, "someone@example.com");
        let empty = serde_json::json!({});
        let codex = serde_json::json!({ "provider": "codex" });
        let state = |window: &_| invoke(window, "setup_state", empty.clone()).unwrap();
        let saved = serde_json::json!({ "saved": true });

        let (app, window, _) = launch_in(home, None);
        assert_eq!(
            state(&window),
            serde_json::json!({ "finished": false, "connections": [] })
        );
        invoke(&window, "codex_account", empty.clone()).unwrap();
        let finished = invoke(&window, "finish_setup", empty.clone());
        assert_eq!(finished.unwrap(), saved);
        let on = serde_json::json!({
            "finished": true, "connections": [{ "provider": "codex", "connected": true }],
        });
        assert_eq!(state(&window), on);
        // Setup never turns on automatic requests.
        let ledger = app.state::<Ledger>().inner().clone();
        let scheduling = || {
            let ledger = ledger.lock().unwrap();
            ledger.as_ref().unwrap().preferences().unwrap().scheduling
        };
        assert!(!scheduling());

        // The next launch reads it again without a check.
        let (app, window, _) = launch_in(home, None);
        let refresher = app.state::<Arc<Refresher>>().inner().clone();
        refresher.refresh(ProviderId::Codex).unwrap().wait();
        let known = invoke(&window, "subscriptions", empty.clone()).unwrap();
        assert!(known["subscriptions"][0]["snapshot"].is_object());

        // After a disconnect nothing reads it, also not after a restart.
        let off = invoke(&window, "disconnect_provider", codex.clone());
        assert_eq!(off.unwrap(), saved);
        let served = || fs::read(cli.with_extension("served")).unwrap().len();
        let before = served();
        assert!(refresher.resume().is_empty());
        for (app, window) in [(app, window), {
            let (app, window, _) = launch_in(home, None);
            (app, window)
        }] {
            assert!(app.state::<Arc<Refresher>>().resume().is_empty());
            let known = invoke(&window, "refresh_subscription", codex.clone()).unwrap();
            assert_eq!(known["subscriptions"], serde_json::json!([]));
            let connections = &state(&window)["connections"];
            assert_eq!(connections[0]["connected"], false);
        }
        assert_eq!(served(), before);
        assert!(!scheduling());

        // Connecting is a check, and shows the account that is signed in now.
        sign_in(&cli, "other@example.com");
        let (_app, window, _) = launch_in(home, None);
        let checked = invoke(&window, "codex_account", empty.clone()).unwrap();
        let label = &checked["answer"]["read"]["snapshot"]["label"]["known"];
        assert!(label.as_str().unwrap().starts_with('o'));
        assert_eq!(state(&window), on);
    }

    #[test]
    fn returning_to_settings_respects_an_unsaved_disconnect() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        sign_in(&cli, "someone@example.com");
        let (_app, window, _) = launch_in(home.path(), None);
        let empty = serde_json::json!({});
        invoke(&window, "codex_account", empty.clone()).unwrap();
        let file = home.path().join("app/storage/usage.sqlite3");
        let db = rusqlite::Connection::open(file).unwrap();
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        let codex = serde_json::json!({ "provider": "codex" });
        assert_eq!(
            invoke(&window, "disconnect_provider", codex).unwrap()["saved"],
            false
        );
        db.execute_batch("ROLLBACK").unwrap();
        let state = || invoke(&window, "setup_state", empty.clone()).unwrap();
        assert_eq!(state()["connections"][0]["connected"], false);
        invoke(&window, "codex_account", empty.clone()).unwrap();
        assert_eq!(state()["connections"][0]["connected"], true);
    }

    #[test]
    fn a_located_cli_is_used_once_chosen_and_never_replaced() {
        let home = tempfile::tempdir().unwrap();
        // Links in the temporary folder's own path are resolved in the list.
        let usual = install_fake_codex(home.path());
        let own = install_fake(&home.path().join("tools"));
        sign_in(&usual, "usual@example.com");
        sign_in(&own, "own@example.com");
        let empty = serde_json::json!({});
        let codex = serde_json::json!({ "provider": "codex" });
        let check = |window: &_| invoke(window, "codex_account", empty.clone()).unwrap();
        let label = |checked: serde_json::Value| {
            let label = &checked["answer"]["read"]["snapshot"]["label"]["known"];
            label.as_str().unwrap().chars().next().unwrap()
        };

        let (_app, window, _) = launch_in(home.path(), Some(own.clone()));
        assert_eq!(label(check(&window)), 'u');
        let picked = invoke(&window, "locate_installation", codex.clone());
        assert_eq!(picked.unwrap(), true);
        let list = invoke(&window, "provider_installations", codex.clone()).unwrap();
        assert_eq!(list[0]["in_use"], true);
        assert_eq!(list[1]["status"], "needs_confirmation");
        assert!(!own.with_extension("ran").exists());
        let body = serde_json::json!({ "provider": "codex", "installation": list[1]["id"] });
        let chosen = invoke(&window, "choose_installation", body).unwrap();
        assert_eq!(chosen["saved"], true);
        // Nothing of the other CLI's account stays.
        let known = invoke(&window, "subscriptions", empty.clone()).unwrap();
        assert_eq!(known["subscriptions"], serde_json::json!([]));
        assert_eq!(label(check(&window)), 'o');

        let (_app, window, _) = launch_in(home.path(), None);
        assert_eq!(label(check(&window)), 'o');
        let cancelled = invoke(&window, "locate_installation", codex.clone());
        assert_eq!(cancelled.unwrap(), false);
        fs::remove_file(&own).unwrap();
        assert_eq!(check(&window)["answer"]["no_cli"], "choice_missing");
    }

    #[test]
    fn a_check_that_comes_too_early_says_when_to_try_again() {
        let home = tempfile::tempdir().unwrap();
        let (app, window, _) = launch_in(home.path(), None);
        let retry_after = Some(Duration::from_secs(600));
        let paused = || ((), Err(AdapterError::Throttled { retry_after }));
        let refresher = app.state::<Arc<Refresher>>();
        refresher.check(ProviderId::Codex, paused).unwrap();
        let refused = invoke(&window, "codex_account", serde_json::json!({}));
        let again_at = refused.unwrap_err()["again_at"].take();
        assert!(again_at.as_str().unwrap().ends_with('Z'));
    }

    #[test]
    fn without_a_store_nothing_is_read_and_a_disconnect_still_holds() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        sign_in(&cli, "someone@example.com");
        fs::write(home.path().join("app"), "not a folder").unwrap();
        let (_app, window, _) = launch_in(home.path(), None);
        let empty = serde_json::json!({});
        assert!(invoke(&window, "setup_state", empty.clone()).is_err());
        assert!(!cli.with_extension("ran").exists());
        invoke(&window, "codex_account", empty.clone()).unwrap();
        let codex = serde_json::json!({ "provider": "codex" });
        let off = invoke(&window, "disconnect_provider", codex).unwrap();
        assert_eq!(off["saved"], false);
        let known = invoke(&window, "subscriptions", empty).unwrap();
        assert_eq!(known["subscriptions"], serde_json::json!([]));
    }

    #[test]
    fn a_hung_cli_does_not_block_the_window_and_dies_on_exit() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        let bin = cli.parent().unwrap();
        fs::write(bin.join("codex.mode"), "hang").unwrap();

        let (app, window, catalog) = launch_in(home.path(), None);
        let ledger = app.state::<Ledger>().inner().clone();
        app.manage(controls::Controls::new(
            ledger,
            false,
            Box::new(|_| Some(false)),
        ));
        let decide = |action| {
            invoke(
                &window,
                "desktop_action",
                serde_json::json!({"action":action}),
            )
            .unwrap()
        };
        assert_eq!(decide("resume")["paused"], false);
        let asking = {
            let window = window.clone();
            std::thread::spawn(move || {
                let body = serde_json::json!({ "provider": "codex" });
                invoke(&window, "provider_installations", body)
            })
        };
        let ran = bin.join("codex.ran");
        let began = Instant::now();
        while !ran.exists() {
            assert!(began.elapsed() < Duration::from_secs(8), "CLI never ran");
            std::thread::sleep(Duration::from_millis(10));
        }
        let asked = Instant::now();
        let version = invoke(&window, "app_version", serde_json::json!({}));
        assert_eq!(version.unwrap(), app_version());
        assert!(asked.elapsed() < Duration::from_secs(1));
        assert!(!asking.is_finished());

        let result = decide("pause");
        assert_eq!(result["saved"], true);
        assert_eq!(result["paused"], true);
        assert!(
            !Store::open(&home.path().join("app"))
                .unwrap()
                .preferences()
                .unwrap()
                .scheduling
        );
        assert!(!asking.is_finished());

        let closing = Instant::now();
        catalog.shut_down();
        assert!(closing.elapsed() < Duration::from_secs(3));
        let found = asking.join().unwrap().unwrap();
        assert_eq!(found[0]["status"], "ready");
        assert!(found[0]["version"].is_null());
        // Windows refuses to delete a running program.
        fs::remove_file(cli).unwrap();
    }
}
