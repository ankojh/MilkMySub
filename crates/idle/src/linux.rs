//! Linux has no answer for every desktop. GNOME has one that names its unit.
//!
//! `GetSessionIdleTime` of `org.freedesktop.ScreenSaver` is not used, because
//! desktops disagree on its unit. The idle hint of logind is not used, because
//! it follows the setting for the lock screen. X11 is not used, because under
//! Wayland it does not see input to other windows.
use std::{
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc,
    },
    thread,
    time::Duration,
};
use zbus::{Connection, block_on, connection};

/// How long the session bus may take.
const PATIENCE: Duration = Duration::from_secs(1);

static BUS: Mutex<Option<Connection>> = Mutex::new(None);
/// A bus that hung once is not asked again until it answers.
static STUCK: AtomicBool = AtomicBool::new(false);

/// Never waits longer than [`PATIENCE`], because it also decides whether a
/// running task has to stop.
pub fn elapsed() -> Option<Duration> {
    if STUCK.load(SeqCst) {
        return None;
    }
    let (answer, answered) = mpsc::channel();
    let work = move || {
        let _ = answer.send(ask());
        STUCK.store(false, SeqCst);
    };
    thread::Builder::new().spawn(work).ok()?;
    match answered.recv_timeout(PATIENCE) {
        Ok(idle) => idle,
        Err(_) => {
            STUCK.store(true, SeqCst);
            // It may have answered just before that.
            if answered.try_recv().is_ok() {
                STUCK.store(false, SeqCst);
            }
            None
        }
    }
}

fn ask() -> Option<Duration> {
    let mut bus = BUS.lock().unwrap_or_else(PoisonError::into_inner);
    let found = block_on(async {
        let connected = match bus.take() {
            Some(connected) => connected,
            None => {
                let builder = connection::Builder::session().method_timeout(PATIENCE);
                builder.build().await?
            }
        };
        let answer = connected.call_method(
            Some("org.gnome.Mutter.IdleMonitor"),
            "/org/gnome/Mutter/IdleMonitor/Core",
            Some("org.gnome.Mutter.IdleMonitor"),
            "GetIdletime",
            &(),
        );
        let milliseconds: u64 = answer.await?.body().deserialize()?;
        zbus::Result::Ok((connected, milliseconds))
    });
    // After an error the next call connects again.
    let (connected, milliseconds) = found.ok()?;
    *bus = Some(connected);
    Some(Duration::from_millis(milliseconds))
}
