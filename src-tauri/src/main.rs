#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use mms_providers::{Catalog, Checked, Codex, Found, Search, SystemClock};
use mms_storage::{Store, Unavailable};
use serde::Deserialize;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tauri::{App, Builder, Manager, RunEvent, Runtime, State};

/// Every ledger operation goes through this state. While it holds an error
/// there is no store to claim from, so nothing can be sent.
type Ledger = Mutex<Result<Store, Unavailable>>;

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

/// Reads the sign-in, plan and limits when the user asks. Sends no prompt.
#[tauri::command]
async fn codex_account(codex: State<'_, Arc<Codex>>) -> Result<Checked, ()> {
    let codex = codex.inner().clone();
    let done = tauri::async_runtime::spawn_blocking(move || codex.check()).await;
    done.map_err(|_| ())
}

fn manage_providers<R: Runtime>(app: &App<R>, search: Search) -> Arc<Catalog> {
    let catalog = Arc::new(Catalog::new(search));
    app.manage(catalog.clone());
    let codex = Codex::new(catalog.clone(), Arc::new(SystemClock));
    app.manage(Arc::new(codex));
    catalog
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
    app.manage(Mutex::new(ledger));
}

fn configure<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder.invoke_handler(tauri::generate_handler![
        app_version,
        storage_status,
        provider_clis,
        codex_account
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
            manage_providers(app, Search::system());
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
        WebviewWindow,
        test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder},
    };

    fn launch(data_dir: tauri::Result<PathBuf>) -> (App<MockRuntime>, WebviewWindow<MockRuntime>) {
        let app = configure(mock_builder()).build(context()).unwrap();
        open_ledger(&app, data_dir);
        manage_providers(&app, Search::in_home(Path::new("")));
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
    fn a_missing_codex_is_an_answer_and_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let (_app, window) = launch(Ok(dir.path().into()));
        let checked = invoke(&window, "codex_account", serde_json::json!({})).unwrap();
        assert_eq!(checked["answer"]["no_cli"], "missing");
        assert_eq!(checked["limits"]["evidence"], "untested");
    }

    #[test]
    fn a_hung_cli_does_not_block_the_window_and_dies_on_exit() {
        // Built by `cargo test --workspace` with the providers crate.
        let suffix = std::env::consts::EXE_SUFFIX;
        let fake = std::env::current_exe()
            .unwrap()
            .ancestors()
            .map(|folder| folder.join(format!("mms-fake-cli{suffix}")))
            .find(|file| file.is_file())
            .expect("run this test with cargo test --workspace");

        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        let cli = bin.join(format!("codex{suffix}"));
        fs::copy(fake, &cli).unwrap();
        fs::write(bin.join("codex.mode"), "hang").unwrap();

        let app = configure(mock_builder()).build(context()).unwrap();
        let catalog = manage_providers(&app, Search::in_home(home.path()));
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
