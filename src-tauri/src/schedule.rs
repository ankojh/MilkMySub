//! Connects the scheduler loop to the desktop app.
use super::*;
use mms_dispatch::{
    Dispatcher, Form, Host, Preview, Refused as NotSaved, Reminders, Schedules, Setup as Plan,
    Sources, Suggestions, View,
};
use mms_domain::{Permission, PoolId};

/// The computer's IANA time zone, such as `Europe/Berlin`.
pub fn zone() -> Option<String> {
    iana_time_zone::get_timezone().ok()
}

/// Unknown until the controls are ready, which counts as paused.
fn paused<R: Runtime>(app: &AppHandle<R>) -> Option<bool> {
    let controls = app.try_state::<controls::Controls>()?;
    Some(controls.current().paused())
}

/// What the schedule screen works with. After the providers are ready.
pub fn manage<R: Runtime>(app: &App<R>, zone: impl Fn() -> Option<String> + Send + Sync + 'static) {
    let handle = app.handle().clone();
    app.manage(Arc::new(Schedules::new(Sources {
        refresher: app.state::<Arc<Refresher>>().inner().clone(),
        adapters: adapters(app),
        ledger: app.state::<Ledger>().inner().clone(),
        clock: Arc::new(SystemClock),
        paused: Box::new(move || paused(&handle)),
        zone: Box::new(zone),
        permission: Permission::scheduled,
        evidence: mms_providers::scheduled_evidence,
    })));
}

/// The confirmed schedules, for [`start`].
pub fn plans<R: Runtime>(
    app: &App<R>,
) -> impl Fn(UtcInstant, &str) -> Vec<Plan> + Send + Sync + use<R> {
    let schedules = app.state::<Arc<Schedules>>().inner().clone();
    move |_, _| schedules.plans()
}

type Shared<'a> = State<'a, Arc<Schedules>>;

async fn off_main<T: Send + 'static>(
    schedules: &Shared<'_>,
    work: impl FnOnce(&Schedules) -> T + Send + 'static,
) -> Result<T, NotSaved> {
    let schedules = schedules.inner().clone();
    let done = tauri::async_runtime::spawn_blocking(move || work(&schedules)).await;
    done.map_err(|_| NotSaved::NotSaved)
}

/// The loop looks again after each change, also after a refused one.
async fn change<R: Runtime>(
    app: AppHandle<R>,
    schedules: Shared<'_>,
    work: impl FnOnce(&Schedules) -> Result<u32, NotSaved> + Send + 'static,
) -> Result<View, NotSaved> {
    let done = off_main(&schedules, |schedules| {
        work(schedules).map(|_| schedules.view())
    });
    let done = done.await;
    wake(&app);
    done?
}

/// Reads no provider, like every command here.
#[tauri::command]
pub async fn schedules(schedules: Shared<'_>) -> Result<View, NotSaved> {
    off_main(&schedules, Schedules::view).await
}

/// What else the user can use during a wait. The window gives no input.
#[tauri::command]
pub async fn suggestions(schedules: Shared<'_>) -> Result<Suggestions, NotSaved> {
    off_main(&schedules, Schedules::suggestions).await
}

#[tauri::command]
pub fn time_zones() -> Vec<String> {
    mms_scheduler::zones()
}

/// Shows what a form would do, without saving it.
#[tauri::command]
pub async fn preview_schedule(
    pool: PoolId,
    form: Form,
    learn: Option<bool>,
    schedules: Shared<'_>,
) -> Result<Preview, NotSaved> {
    off_main(&schedules, move |s| {
        s.preview_edit(pool, &form, learn.unwrap_or(false))
    })
    .await?
}

#[tauri::command]
pub async fn save_schedule<R: Runtime>(
    app: AppHandle<R>,
    pool: PoolId,
    revision: u32,
    form: Form,
    schedules: Shared<'_>,
) -> Result<View, NotSaved> {
    let reminder = form.reminder;
    let view = change(app.clone(), schedules, move |s| {
        s.save(pool, revision, &form)
    })
    .await?;
    if reminder && let Some(reminders) = app.try_state::<Arc<Reminders>>() {
        reminders.ask();
    }
    Ok(view)
}

/// `first` is the time that the user has confirmed.
#[tauri::command]
pub async fn enable_schedule<R: Runtime>(
    app: AppHandle<R>,
    pool: PoolId,
    revision: u32,
    first: UtcInstant,
    schedules: Shared<'_>,
) -> Result<View, NotSaved> {
    change(app, schedules, move |s| s.enable(pool, revision, first)).await
}

/// Never fails. All schedules without a pool.
#[tauri::command]
pub async fn disable_schedule<R: Runtime>(
    app: AppHandle<R>,
    pool: Option<PoolId>,
    schedules: Shared<'_>,
) -> Result<View, NotSaved> {
    let work = move |schedules: &Schedules| {
        schedules.disable(pool);
        schedules.view()
    };
    let view = off_main(&schedules, work).await;
    wake(&app);
    view
}

/// Skips one workday. Without a day it takes a skip back.
#[tauri::command]
pub async fn skip_request<R: Runtime>(
    app: AppHandle<R>,
    pool: PoolId,
    revision: u32,
    work_date: Option<String>,
    schedules: Shared<'_>,
) -> Result<View, NotSaved> {
    let work = move |schedules: &Schedules| match work_date {
        Some(day) => schedules.skip(pool, revision, &day),
        None => schedules.undo_skip(pool, revision),
    };
    change(app, schedules, work).await
}

/// Only in the one running copy, after its providers and controls are ready.
/// The event `scheduler` tells what happens to each start.
pub fn start<R: Runtime>(
    app: &App<R>,
    zone: impl Fn() -> Option<String> + Send + Sync + 'static,
    plans: impl Fn(UtcInstant, &str) -> Vec<Plan> + Send + Sync + 'static,
) {
    let (handle, window) = (app.handle().clone(), app.handle().clone());
    let dispatcher = Dispatcher::new(Host {
        refresher: app.state::<Arc<Refresher>>().inner().clone(),
        adapters: adapters(app),
        ledger: app.state::<Ledger>().inner().clone(),
        clock: Arc::new(SystemClock),
        plans: Box::new(plans),
        paused: Box::new(move || paused(&handle)),
        zone: Box::new(zone),
        permission: Permission::scheduled,
        evidence: mms_providers::scheduled_evidence,
        publish: Box::new(move |event| {
            // Without a window nobody has to know. The ledger has the result.
            let _ = window.emit("scheduler", event);
        }),
    });
    // Without its thread nothing is ever sent.
    let _ = dispatcher.start();
    app.manage(dispatcher);
}

/// A plan may depend on what has just changed.
pub fn wake<R: Runtime>(app: &AppHandle<R>) {
    if let Some(dispatcher) = app.try_state::<Arc<Dispatcher>>() {
        dispatcher.wake();
    }
    if let Some(reminders) = app.try_state::<Arc<Reminders>>() {
        reminders.wake();
    }
    queue::wake(app);
}

pub fn stop<R: Runtime>(app: &AppHandle<R>) {
    queue::stop(app);
    if let Some(dispatcher) = app.try_state::<Arc<Dispatcher>>() {
        dispatcher.stop();
    }
    if let Some(reminders) = app.try_state::<Arc<Reminders>>() {
        reminders.stop();
    }
}
