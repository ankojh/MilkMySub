//! Connects the optional queue to the desktop app. The window can only change
//! the queue and read it. No command runs a task: [`Runner`] does that by itself,
//! and only with a [`JobPermission`], which no provider has in this version.
use super::*;
use mms_dispatch::{
    Dispatcher, LimitsForm, Package, Queue, QueueView, Refused as NotSaved, Runner, Schedules,
    Signals, TaskForm,
};
use mms_domain::JobPermission;
use mms_storage::{TaskChange, TaskResult};
use std::sync::OnceLock;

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
    queue: Arc<Queue>,
    pick: Pick,
    /// Empty until [`start`].
    pub runner: OnceLock<Arc<Runner>>,
}

/// What the app that is released goes by.
pub fn signals<R: Runtime>(app: &App<R>) -> Signals {
    let handle = app.handle().clone();
    Signals {
        idle: Box::new(mms_idle::elapsed),
        bounded: mms_providers::job_bound,
        job_permission: JobPermission::of,
        next_start: Box::new(move |pool| handle.try_state::<Arc<Dispatcher>>()?.next_start(pool)),
    }
}

/// After [`schedule::manage`].
pub fn manage<R: Runtime>(app: &App<R>, signals: Signals, pick: Pick, home: Option<PathBuf>) {
    let schedules = app.state::<Arc<Schedules>>().inner().clone();
    app.manage(Arc::new(Host {
        queue: Arc::new(Queue::new(schedules, signals, home)),
        pick,
        runner: OnceLock::new(),
    }));
}

/// After [`schedule::start`]. The event `scheduler` tells about tasks too.
pub fn start<R: Runtime>(app: &App<R>) {
    let host = app.state::<Arc<Host>>();
    let dispatcher = app.state::<Arc<Dispatcher>>().inner().clone();
    let window = app.handle().clone();
    let runner = Runner::new(host.queue.clone(), dispatcher, move |event| {
        // Without a window nobody has to know. The ledger has the result.
        let _ = window.emit("scheduler", event);
    });
    // Without its thread no task ever runs.
    let _ = runner.start();
    let _ = host.runner.set(runner);
}

impl Host {
    fn wake(&self) {
        if let Some(runner) = self.runner.get() {
            runner.wake();
        }
    }
}

pub fn wake<R: Runtime>(app: &AppHandle<R>) {
    if let Some(host) = app.try_state::<Arc<Host>>() {
        host.wake();
    }
}

pub fn stop<R: Runtime>(app: &AppHandle<R>) {
    let host = app.try_state::<Arc<Host>>();
    if let Some(runner) = host.as_ref().and_then(|host| host.runner.get()) {
        runner.stop();
    }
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
        let done = work(host);
        host.wake();
        done?;
        host.queue.view().ok_or(NotSaved::NotSaved)
    })
    .await
}

/// The tasks and the dry run.
#[tauri::command]
pub async fn queue(host: Shared<'_>) -> Result<QueueView, NotSaved> {
    off_main(host, |host| host.queue.view().ok_or(NotSaved::NotSaved)).await
}

/// The only command that shows what a model wrote. The window shows it as plain
/// text.
#[tauri::command]
pub async fn read_queue_result(id: i64, host: Shared<'_>) -> Result<TaskResult, NotSaved> {
    off_main(host, move |host| host.queue.result(id)).await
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
