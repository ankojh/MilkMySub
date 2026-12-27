//! Connects the optional queue to the window. It is a preview: nothing here
//! starts a CLI, reads a provider or sends a request.
use super::*;
use mms_dispatch::{
    LimitsForm, Package, Queue, QueueView, Refused as NotSaved, Schedules, Signals, TaskForm,
};
use mms_storage::TaskChange;

/// The native dialog for the input of a task. None when the user cancels it.
pub type Pick = Box<dyn Fn() -> Option<PathBuf> + Send + Sync>;

pub fn pick_file(app: AppHandle) -> Pick {
    Box::new(move || {
        let mut dialog = app.dialog().file();
        dialog = dialog.set_title("Select the text file for this task");
        if let Some(window) = app.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        dialog.blocking_pick_file()?.into_path().ok()
    })
}

pub struct Host {
    queue: Queue,
    pick: Pick,
}

/// After [`schedule::manage`].
pub fn manage<R: Runtime>(app: &App<R>, pick: Pick, home: Option<PathBuf>) {
    let schedules = app.state::<Arc<Schedules>>().inner().clone();
    let queue = Queue::new(schedules, Signals::missing(), home);
    app.manage(Arc::new(Host { queue, pick }));
}

type Shared<'a> = State<'a, Arc<Host>>;

async fn off_main<T: Send + 'static>(
    host: Shared<'_>,
    work: impl FnOnce(&Host) -> Result<T, NotSaved> + Send + 'static,
) -> Result<T, NotSaved> {
    let host = host.inner().clone();
    let done = tauri::async_runtime::spawn_blocking(move || work(&host)).await;
    done.map_err(|_| NotSaved::NotSaved)?
}

/// Answers with the queue as it is after the change.
async fn change(
    host: Shared<'_>,
    work: impl FnOnce(&Host) -> Result<(), NotSaved> + Send + 'static,
) -> Result<QueueView, NotSaved> {
    off_main(host, |host| {
        work(host)?;
        host.queue.view().ok_or(NotSaved::NotSaved)
    })
    .await
}

/// The tasks and the dry run.
#[tauri::command]
pub async fn queue(host: Shared<'_>) -> Result<QueueView, NotSaved> {
    change(host, |_| Ok(())).await
}

#[tauri::command]
pub async fn switch_queue(on: bool, host: Shared<'_>) -> Result<QueueView, NotSaved> {
    change(host, move |host| host.queue.switch(on)).await
}

#[tauri::command]
pub async fn set_queue_limits(limits: LimitsForm, host: Shared<'_>) -> Result<QueueView, NotSaved> {
    change(host, move |host| host.queue.set_limits(&limits)).await
}

/// The host opens the dialog. The window sends no path.
#[tauri::command]
pub async fn add_queue_task(form: TaskForm, host: Shared<'_>) -> Result<QueueView, NotSaved> {
    change(host, move |host| host.queue.add(&form, &*host.pick)).await
}

#[tauri::command]
pub async fn edit_queue_task(
    id: i64,
    form: TaskForm,
    host: Shared<'_>,
) -> Result<QueueView, NotSaved> {
    change(host, move |host| host.queue.edit(id, &form)).await
}

#[tauri::command]
pub async fn replace_queue_input(id: i64, host: Shared<'_>) -> Result<QueueView, NotSaved> {
    change(host, move |host| host.queue.replace_input(id, &*host.pick)).await
}

/// The only command that shows the input of a task.
#[tauri::command]
pub async fn preview_queue_task(id: i64, host: Shared<'_>) -> Result<Package, NotSaved> {
    off_main(host, move |host| host.queue.preview(id)).await
}

#[tauri::command]
pub async fn approve_queue_task(
    id: i64,
    digest: String,
    host: Shared<'_>,
) -> Result<QueueView, NotSaved> {
    change(host, move |host| host.queue.approve(id, &digest)).await
}

#[tauri::command]
pub async fn change_queue_task(
    id: i64,
    action: TaskChange,
    host: Shared<'_>,
) -> Result<QueueView, NotSaved> {
    change(host, move |host| host.queue.change(id, action)).await
}
