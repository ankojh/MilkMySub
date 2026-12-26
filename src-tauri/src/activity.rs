//! Connects Activity, the reminders and the diagnostics to the desktop app.
//! Nothing here reads a provider or sends a request.
use super::*;
use mms_dispatch::{Access, Choices, Chosen, Notice, Notifier, Reminders, Rows, Schedules};
use mms_storage::Filter;
use tauri_plugin_notification::NotificationExt;

/// The notifications of this computer.
pub struct Desktop<R: Runtime>(pub AppHandle<R>);

/// Whether anything on the session bus shows notifications. A bus that hangs
/// must not hold up the reminder inside the app.
#[cfg(target_os = "linux")]
fn service() -> Option<bool> {
    let (answer, answered) = std::sync::mpsc::channel();
    let ask = move || {
        let _ = answer.send(notify_rust::get_server_information().is_ok());
    };
    std::thread::Builder::new().spawn(ask).ok()?;
    answered.recv_timeout(Duration::from_secs(2)).ok()
}

impl<R: Runtime> Notifier for Desktop<R> {
    /// The plugin says "granted" on every desktop system without asking it. So
    /// this never repeats that.
    fn access(&self) -> Access {
        #[cfg(target_os = "linux")]
        if service() == Some(false) {
            return Access::NoService;
        }
        Access::Unknown
    }

    fn ask(&self) {
        let _ = self.0.notification().request_permission();
    }

    fn show(&self, title: &str, body: &str) -> bool {
        if self.access() == Access::NoService {
            return false;
        }
        let notification = self.0.notification().builder();
        notification.title(title).body(body).show().is_ok()
    }
}

/// The native dialog for the report. None when the user cancels it.
pub type SaveAs = Box<dyn Fn() -> Option<PathBuf> + Send + Sync>;

pub fn save_as(app: AppHandle) -> SaveAs {
    Box::new(move || {
        let mut dialog = app.dialog().file();
        dialog = dialog
            .set_title("Save the report")
            .set_file_name("milkmysub-report.txt");
        if let Some(window) = app.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        dialog.blocking_save_file()?.into_path().ok()
    })
}

pub struct Report {
    save_as: SaveAs,
    /// What the window shows. The file gets exactly this.
    shown: Mutex<Option<String>>,
}

/// After [`schedule::manage`]. The event `reminders` has no content.
pub fn manage<R: Runtime>(app: &App<R>, notifier: Arc<dyn Notifier>, save_as: SaveAs) {
    let schedules = app.state::<Arc<Schedules>>().inner().clone();
    let window = app.handle().clone();
    let changed = move || {
        let _ = window.emit("reminders", ());
    };
    app.manage(Reminders::new(schedules, notifier, changed));
    app.manage(Arc::new(Report {
        save_as,
        shown: Mutex::default(),
    }));
}

/// Only in the one running copy. Apart from the loop that sends.
pub fn start<R: Runtime>(app: &App<R>) {
    // Without its thread there are no reminders, and the rest works.
    let _ = app.state::<Arc<Reminders>>().start();
}

type Shared<'a> = State<'a, Arc<Reminders>>;

async fn off_main<S: Send + Sync + 'static, T: Send + 'static>(
    state: &State<'_, Arc<S>>,
    work: impl FnOnce(&S) -> T + Send + 'static,
) -> Result<T, ()> {
    let state = state.inner().clone();
    let done = tauri::async_runtime::spawn_blocking(move || work(&state)).await;
    done.map_err(|_| ())
}

/// Rejects when the store can't be read.
#[tauri::command]
pub async fn activity(
    filter: Filter,
    limit: u32,
    schedules: State<'_, Arc<Schedules>>,
) -> Result<Rows, ()> {
    let read = move |schedules: &Schedules| schedules.activity(&filter, limit);
    off_main(&schedules, read).await?.ok_or(())
}

#[tauri::command]
pub fn notices(reminders: Shared<'_>) -> Vec<Notice> {
    reminders.notices()
}

#[tauri::command]
pub fn dismiss_notice(number: u64, reminders: Shared<'_>) -> Vec<Notice> {
    reminders.dismiss(number)
}

#[tauri::command]
pub async fn reminder_choices(reminders: Shared<'_>) -> Result<Choices, ()> {
    off_main(&reminders, Reminders::choices).await?.ok_or(())
}

/// Rejects when nothing was saved.
#[tauri::command]
pub async fn choose_reminders(chosen: Chosen, reminders: Shared<'_>) -> Result<Choices, ()> {
    let work = move |reminders: &Reminders| {
        let saved = reminders.choose(&chosen);
        reminders.wake();
        saved.then(|| reminders.choices()).flatten()
    };
    off_main(&reminders, work).await?.ok_or(())
}

/// Whether the system took it.
#[tauri::command]
pub async fn try_notification(reminders: Shared<'_>) -> Result<bool, ()> {
    off_main(&reminders, Reminders::try_out).await
}

/// Whether it was saved. Older history is deleted at once.
#[tauri::command]
pub async fn keep_history(days: u16, schedules: State<'_, Arc<Schedules>>) -> Result<bool, ()> {
    off_main(&schedules, move |s| s.keep_for(days)).await
}

#[tauri::command]
pub async fn clear_history(schedules: State<'_, Arc<Schedules>>) -> Result<bool, ()> {
    off_main(&schedules, Schedules::clear).await
}

#[tauri::command]
pub async fn report(
    report: State<'_, Arc<Report>>,
    reminders: Shared<'_>,
    schedules: State<'_, Arc<Schedules>>,
) -> Result<String, ()> {
    let access = off_main(&reminders, Reminders::access).await?;
    let text = off_main(&schedules, move |s| s.report(access)).await?;
    let mut shown = report.shown.lock().unwrap_or_else(|e| e.into_inner());
    *shown = Some(text.clone());
    Ok(text)
}

/// False when the user cancels. The window sends neither the text nor a path.
#[tauri::command]
pub async fn save_report(report: State<'_, Arc<Report>>) -> Result<bool, ()> {
    let work = |report: &Report| {
        let shown = report.shown.lock().unwrap_or_else(|e| e.into_inner());
        let text = shown.clone().ok_or(())?;
        drop(shown);
        match (report.save_as)() {
            Some(path) => std::fs::write(path, text).map(|()| true).map_err(|_| ()),
            None => Ok(false),
        }
    };
    off_main(&report, work).await?
}
