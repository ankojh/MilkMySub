//! Connects the scheduler loop to the desktop app.
use super::*;
use mms_dispatch::{Dispatcher, Host, Setup as Plan};
use mms_domain::Permission;

/// The computer's IANA time zone, such as `Europe/Berlin`.
pub fn zone() -> Option<String> {
    iana_time_zone::get_timezone().ok()
}

/// No screen saves a complete schedule yet, so there is nothing to start.
pub fn plans(_: UtcInstant, _: &str) -> Vec<Plan> {
    Vec::new()
}

/// Only in the one running copy, after its providers and controls are ready.
/// The event `scheduler` tells what happens to each start.
pub fn start<R: Runtime>(
    app: &App<R>,
    zone: impl Fn() -> Option<String> + Send + Sync + 'static,
    plans: impl Fn(UtcInstant, &str) -> Vec<Plan> + Send + Sync + 'static,
) {
    let (controls, window) = (app.handle().clone(), app.handle().clone());
    let dispatcher = Dispatcher::new(Host {
        refresher: app.state::<Arc<Refresher>>().inner().clone(),
        adapters: adapters(app),
        ledger: app.state::<Ledger>().inner().clone(),
        clock: Arc::new(SystemClock),
        plans: Box::new(plans),
        paused: Box::new(move || {
            let controls = controls.try_state::<controls::Controls>()?;
            Some(controls.current().paused())
        }),
        zone: Box::new(zone),
        permission: Permission::of,
        evidence: mms_providers::start_evidence,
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
}

pub fn stop<R: Runtime>(app: &AppHandle<R>) {
    if let Some(dispatcher) = app.try_state::<Arc<Dispatcher>>() {
        dispatcher.stop();
    }
}
