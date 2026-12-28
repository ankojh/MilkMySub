//! The OS releases this lock even on a crash. A second desktop launch leaves a
//! coalesced focus request, including during startup or without a session bus.
//! Neither process needs to open SQLite to communicate.
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

pub struct Instance {
    lock: File,
    request: PathBuf,
}

impl Instance {
    /// Takes the lock for the desktop app. When another copy already holds it,
    /// leaves a `show-window` focus request so the running window comes forward.
    pub fn acquire(dir: &Path) -> io::Result<Option<Self>> {
        Self::acquire_inner(dir, true)
    }

    /// Takes the same lock for the live CLI without leaving a `show-window`
    /// request when another copy already holds it.
    pub fn acquire_quiet(dir: &Path) -> io::Result<Option<Self>> {
        Self::acquire_inner(dir, false)
    }

    fn acquire_inner(dir: &Path, request_focus: bool) -> io::Result<Option<Self>> {
        fs::create_dir_all(dir)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("instance.lock"))?;
        let request = dir.join("show-window");
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self { lock, request })),
            Err(fs::TryLockError::WouldBlock) => {
                if request_focus {
                    match File::create_new(request) {
                        Ok(_) => (),
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                        Err(e) => return Err(e),
                    }
                }
                Ok(None)
            }
            Err(fs::TryLockError::Error(e)) => Err(e),
        }
    }

    pub fn requested(&self) -> bool {
        self.request.exists() && fs::remove_file(&self.request).is_ok()
    }
}

/// Closing the file is not enough: a CLI that is just being started still has
/// a copy, which would keep the lock.
impl Drop for Instance {
    fn drop(&mut self) {
        let _ = self.lock.unlock();
    }
}

#[test]
fn simultaneous_launches_focus_one_owner_and_release_on_exit() {
    let home = tempfile::tempdir().unwrap();
    let start = std::sync::Barrier::new(2);
    let launch = || {
        start.wait();
        Instance::acquire(home.path()).unwrap()
    };
    let (a, b) = std::thread::scope(|scope| {
        let other = scope.spawn(launch);
        (launch(), other.join().unwrap())
    });
    assert_ne!(a.is_some(), b.is_some());
    let owner = a.or(b).unwrap();
    assert!(owner.requested());
    assert!(!owner.requested());
    // A process being started holds a copy of every open file for a moment.
    let _copy = owner.lock.try_clone().unwrap();
    drop(owner);
    assert!(Instance::acquire(home.path()).unwrap().is_some());
}
