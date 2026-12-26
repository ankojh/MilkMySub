#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use mms_storage::{Store, Unavailable};
use std::{path::PathBuf, sync::Mutex};
use tauri::{App, Builder, Manager, Runtime, State};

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
    builder.invoke_handler(tauri::generate_handler![app_version, storage_status])
}

// Expand once so macOS test builds embed a single Info.plist.
fn context<R: Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

fn main() {
    configure(Builder::default())
        .setup(|app| {
            open_ledger(app, app.path().app_data_dir());
            Ok(())
        })
        .run(context())
        .expect("could not start MilkMySub");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tauri::{
        WebviewWindow,
        test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder},
    };

    fn launch(data_dir: tauri::Result<PathBuf>) -> (App<MockRuntime>, WebviewWindow<MockRuntime>) {
        let app = configure(mock_builder()).build(context()).unwrap();
        open_ledger(&app, data_dir);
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
}
