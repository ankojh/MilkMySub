#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use tauri::{Builder, Manager, Runtime};

#[tauri::command]
fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn configure<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder.invoke_handler(tauri::generate_handler![app_version])
}

// Expand once so macOS test builds embed a single Info.plist.
fn context<R: Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

fn main() {
    configure(Builder::default())
        .setup(|app| {
            let mut store = mms_storage::Store::open(&app.path().app_data_dir()?)?;
            store.cleanup_now()?;
            app.manage(std::sync::Mutex::new(store));
            Ok(())
        })
        .run(context())
        .expect("could not start MilkMySub");
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::test::{INVOKE_KEY, get_ipc_response, mock_builder};

    #[test]
    fn local_webview_can_read_version_but_cannot_run_commands() {
        let app = configure(mock_builder()).build(context()).unwrap();
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let invoke = |cmd: &str, body| {
            get_ipc_response(
                &window,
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
        };

        assert_eq!(
            invoke("app_version", serde_json::json!({}))
                .unwrap()
                .deserialize::<String>()
                .unwrap(),
            app_version()
        );
        for cmd in ["execute", "plugin:shell|execute", "plugin:shell|spawn"] {
            assert!(invoke(cmd, serde_json::json!({"program":"echo", "args":["probe"]})).is_err());
        }
    }
}
