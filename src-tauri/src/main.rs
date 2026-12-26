#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use mms_domain::{
    ProviderId,
    adapter::{Adapter, AdapterError, Inspection},
};
use mms_providers::{
    Answer, Catalog, Change, Checked, Claude, Codex, Found, Listed, NoLimits, OpenCode, Refused,
    Search, Setup, StatusLine, SystemClock,
};
use mms_refresh::{Ledger, Refresher, Subscriptions};
use mms_storage::{Store, Unavailable};
use serde::Deserialize;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{App, AppHandle, Builder, Emitter, Manager, RunEvent, Runtime, State};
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

/// Everything the UI may ask of the provider CLIs. Any other name is rejected
/// before Rust code runs, and none carries a path, argument or command.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum CliOperation {
    Discover,
}

/// Runs off the main thread, so a slow CLI never freezes the window.
#[tauri::command]
async fn provider_clis(
    operation: CliOperation,
    catalog: State<'_, Arc<Catalog>>,
) -> Result<Vec<Found>, ()> {
    let catalog = catalog.inner().clone();
    let work = move || match operation {
        CliOperation::Discover => catalog.discover(&|| false),
    };
    let done = tauri::async_runtime::spawn_blocking(work).await;
    done.map_err(|_| ())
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

/// Runs a check in Settings through the refresher, so the window and later
/// readings share one result. None when the provider said to wait longer.
async fn check<P: Send + 'static>(
    refresher: &Arc<Refresher>,
    provider: ProviderId,
    read: impl FnOnce() -> Checked<P> + Send + 'static,
    problem: fn(&P) -> Option<AdapterError>,
) -> Result<Checked<P>, ()> {
    let refresher = refresher.clone();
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
    let work = move || refresher.check(provider, read);
    let done = tauri::async_runtime::spawn_blocking(work).await;
    done.map_err(|_| ())?.ok_or(())
}

/// Reads the sign-in, plan and limits when the user asks. Sends no prompt.
#[tauri::command]
async fn codex_account(
    codex: State<'_, Arc<Codex>>,
    refresher: State<'_, Arc<Refresher>>,
) -> Result<Checked<AdapterError>, ()> {
    let codex = codex.inner().clone();
    let read = move || codex.check();
    check(&refresher, ProviderId::Codex, read, |error| Some(*error)).await
}

/// Reads the sign-in, and limits that a status line passed on. Sends no prompt.
#[tauri::command]
async fn claude_account(
    claude: State<'_, Arc<Claude>>,
    refresher: State<'_, Arc<Refresher>>,
) -> Result<Checked<NoLimits>, ()> {
    let claude = claude.inner().clone();
    let read = move || claude.check();
    check(&refresher, ProviderId::ClaudeCode, read, |_| None).await
}

/// Reads which providers are set up in OpenCode. Sends no prompt.
#[tauri::command]
async fn open_code_account(
    open_code: State<'_, Arc<OpenCode>>,
    refresher: State<'_, Arc<Refresher>>,
) -> Result<Checked<Listed>, ()> {
    let open_code = open_code.inner().clone();
    let read = move || open_code.check();
    check(&refresher, ProviderId::OpenCode, read, |_| None).await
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

/// Needs the state of `open_ledger`. No provider is read before its check.
fn manage_providers<R: Runtime>(
    app: &App<R>,
    search: Search,
    status_line: StatusLine,
) -> Arc<Catalog> {
    let catalog = Arc::new(Catalog::new(search));
    app.manage(catalog.clone());
    let clock = Arc::new(SystemClock);
    let codex = Arc::new(Codex::new(catalog.clone(), clock.clone()));
    app.manage(codex.clone());
    let claude = Arc::new(Claude::new(catalog.clone(), clock.clone(), status_line));
    app.manage(claude.clone());
    let open_code = Arc::new(OpenCode::new(catalog.clone(), clock.clone()));
    app.manage(open_code.clone());

    let adapters: Vec<(ProviderId, Arc<dyn Adapter>)> = vec![
        (ProviderId::Codex, codex),
        (ProviderId::ClaudeCode, claude),
        (ProviderId::OpenCode, open_code),
    ];
    let ledger = app.state::<Ledger>().inner().clone();
    let window = app.handle().clone();
    let publish = move |changed| {
        // Without a window nobody has to know.
        let _ = window.emit("subscriptions", changed);
    };
    app.manage(Refresher::new(adapters, ledger, clock, publish));
    catalog
}

/// Keeps the subscriptions up to date while the user can see the window.
fn keep_fresh<R: Runtime>(app: AppHandle<R>) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(5));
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
        app_version,
        storage_status,
        provider_clis,
        subscriptions,
        refresh_subscription,
        codex_account,
        claude_account,
        open_code_account,
        claude_status_line,
        change_claude_status_line
    ])
}

// Expand once so macOS test builds embed a single Info.plist.
fn context<R: Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

fn main() {
    configure(Builder::default())
        .setup(|app| {
            open_ledger(app, app.path().app_data_dir());
            // Without a folder the status line cannot be set up.
            let data_dir = app.path().app_data_dir().unwrap_or_default();
            manage_providers(app, Search::system(), StatusLine::system(&data_dir));
            keep_fresh(app.handle().clone());
            Ok(())
        })
        .build(context())
        .expect("could not start MilkMySub")
        .run(|app, event| {
            if let RunEvent::Exit = event {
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

    fn launch(data_dir: tauri::Result<PathBuf>) -> (App<MockRuntime>, WebviewWindow<MockRuntime>) {
        let app = configure(mock_builder()).build(context()).unwrap();
        open_ledger(&app, data_dir);
        let nowhere = Path::new("");
        manage_providers(&app, Search::in_home(nowhere), status_line(nowhere));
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
    fn only_known_cli_operations_are_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let (_app, window) = launch(Ok(dir.path().into()));
        let ask = |body| invoke(&window, "provider_clis", body);
        let found = ask(serde_json::json!({"operation":"discover"}));
        assert_eq!(found.unwrap(), serde_json::json!([]));
        for operation in ["version", "run", "Discover", "discover --help", ""] {
            assert!(ask(serde_json::json!({ "operation": operation })).is_err());
        }
        assert!(ask(serde_json::json!({})).is_err());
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
        let app = configure(mock_builder()).build(context()).unwrap();
        open_ledger(&app, Ok(home.join("app")));
        manage_providers(&app, Search::in_home(home), status_line(home));
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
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
        let suffix = std::env::consts::EXE_SUFFIX;
        let fake = std::env::current_exe()
            .unwrap()
            .ancestors()
            .map(|folder| folder.join(format!("mms-fake-cli{suffix}")))
            .find(|file| file.is_file())
            .expect("run this test with cargo test --workspace");
        let bin = home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        let cli = bin.join(format!("codex{suffix}"));
        fs::copy(fake, &cli).unwrap();
        cli
    }

    #[test]
    fn a_check_switches_refreshes_on_and_every_window_reads_the_same() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        let signed_in = serde_json::json!({
            "account": {
                "type": "chatgpt", "email": "someone@example.com",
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

        let app = configure(mock_builder()).build(context()).unwrap();
        open_ledger(&app, Ok(home.path().join("app")));
        manage_providers(&app, Search::in_home(home.path()), status_line(home.path()));
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let events = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
        let sink = events.clone();
        window.listen("subscriptions", move |event| {
            let payload = serde_json::from_str(event.payload()).unwrap();
            sink.lock().unwrap().push(payload);
        });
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
        assert_eq!(events.lock().unwrap().last(), Some(&known));

        let served = || fs::read(cli.with_extension("served")).unwrap().len();
        assert_eq!(served(), 1);
        let again = ask("refresh_subscription", codex).unwrap();
        assert_eq!(served(), 2);
        assert!(again["revision"].as_u64() > known["revision"].as_u64());
        assert_eq!(events.lock().unwrap().last(), Some(&again));

        // Both readings are saved, without anything private.
        let file = home.path().join("app/storage/usage.sqlite3");
        let db = rusqlite::Connection::open(&file).unwrap();
        let count = "SELECT count(*) FROM observations";
        let samples: i64 = db.query_row(count, [], |row| row.get(0)).unwrap();
        assert_eq!(samples, 2);
        let saved = String::from_utf8_lossy(&fs::read(file).unwrap()).into_owned();
        assert!(!saved.contains("private") && !saved.contains("someone@"));
    }

    #[test]
    fn a_hung_cli_does_not_block_the_window_and_dies_on_exit() {
        let home = tempfile::tempdir().unwrap();
        let cli = install_fake_codex(home.path());
        let bin = cli.parent().unwrap();
        fs::write(bin.join("codex.mode"), "hang").unwrap();

        let app = configure(mock_builder()).build(context()).unwrap();
        open_ledger(&app, Ok(home.path().join("app")));
        let catalog =
            manage_providers(&app, Search::in_home(home.path()), status_line(home.path()));
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let asking = {
            let window = window.clone();
            std::thread::spawn(move || {
                let body = serde_json::json!({"operation":"discover"});
                invoke(&window, "provider_clis", body)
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
