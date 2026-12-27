//! Deterministic test doubles, available to downstream crates.
use super::{adapter::*, *};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

pub struct FakeClock {
    wall: Mutex<UtcInstant>,
    elapsed: Mutex<Duration>,
}

impl FakeClock {
    pub fn new(now: UtcInstant) -> Self {
        Self {
            wall: Mutex::new(now),
            elapsed: Mutex::new(Duration::ZERO),
        }
    }
    pub fn set_wall(&self, now: UtcInstant) {
        *self.wall.lock().unwrap() = now;
    }
    pub fn advance_timer(&self, by: Duration) {
        *self.elapsed.lock().unwrap() += by;
    }
}
impl WallClock for FakeClock {
    fn now(&self) -> UtcInstant {
        *self.wall.lock().unwrap()
    }
}
impl MonotonicTimer for FakeClock {
    fn elapsed(&self) -> Duration {
        *self.elapsed.lock().unwrap()
    }
}

pub struct FakeProvider {
    pub snapshot: Snapshot,
    pub capabilities: Capabilities,
    pub refresh_result: Option<Outcome<Snapshot>>,
    /// Comes with every snapshot.
    pub problem: Option<AdapterError>,
    pub receipt: Outcome<Receipt>,
    pub refreshes: AtomicUsize,
    pub requests: AtomicUsize,
}

impl FakeProvider {
    pub fn new(snapshot: Snapshot) -> Self {
        Self {
            snapshot,
            capabilities: Capabilities {
                discover: true,
                inspect: true,
                refresh: true,
                execute: false,
                link: false,
            },
            refresh_result: None,
            problem: None,
            receipt: Err(AdapterError::Unsupported),
            refreshes: AtomicUsize::new(0),
            requests: AtomicUsize::new(0),
        }
    }
    fn inspection(&self, snapshot: &Snapshot) -> Inspection {
        Inspection {
            snapshot: snapshot.clone(),
            problem: self.problem,
        }
    }
    fn check(&self, enabled: bool, installation: InstallationId) -> Outcome<()> {
        if !enabled {
            return Err(AdapterError::Unsupported);
        }
        if installation != self.snapshot.installation.id {
            return Err(AdapterError::IncompatibleCli);
        }
        Ok(())
    }
}

impl Adapter for FakeProvider {
    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }
    fn discover(&self) -> Outcome<Vec<Installation>> {
        self.check(self.capabilities.discover, self.snapshot.installation.id)?;
        Ok(vec![self.snapshot.installation.clone()])
    }
    fn inspect(&self, id: InstallationId) -> Outcome<Inspection> {
        self.check(self.capabilities.inspect, id)?;
        Ok(self.inspection(&self.snapshot))
    }
    fn refresh(&self, id: InstallationId, account: AccountRef) -> Outcome<Inspection> {
        self.check(self.capabilities.refresh, id)?;
        self.refreshes.fetch_add(1, Ordering::Relaxed);
        let next = self
            .refresh_result
            .as_ref()
            .map_or(Ok(&self.snapshot), |r| r.as_ref().map_err(|e| *e))?;
        let unnamed = self.problem.is_some() && matches!(next.account, Field::Missing(_));
        if next.account != Field::Known(account) && !unnamed {
            return Err(AdapterError::AccountChanged);
        }
        Ok(self.inspection(next))
    }
    fn execute(&self, request: Request<'_>) -> Outcome<Receipt> {
        self.check(self.capabilities.execute, request.installation)?;
        if (request.cancelled)() {
            return Err(AdapterError::Cancelled);
        }
        let Field::Known(pools) = &self.snapshot.pools else {
            return Err(AdapterError::UnavailableField);
        };
        if !(0..pools.len()).any(|i| self.snapshot.confirmed_pool(i) == Some(request.pool)) {
            return Err(AdapterError::AccountChanged);
        }
        let receipt = self.receipt?;
        self.requests.fetch_add(1, Ordering::Relaxed);
        Ok(receipt)
    }
}

/// What every adapter that can only read must do. Give it one with a single
/// installation and a signed-in account that has a confirmed allowance.
/// Panics at the first difference.
pub fn check_read_only(adapter: &dyn Adapter) {
    let can = adapter.capabilities();
    assert!(can.discover && can.inspect && can.refresh && !can.execute);
    let found = adapter.discover().unwrap();
    let [installation] = &found[..] else {
        panic!("Expected one installation");
    };
    let read = adapter.inspect(installation.id).unwrap();
    assert_eq!(read.problem, None);
    assert_eq!(&read.snapshot.installation, installation);
    let pool = read.snapshot.confirmed_pool(0).unwrap();
    let again = adapter.refresh(installation.id, pool.account).unwrap();
    assert_eq!(again.snapshot.confirmed_pool(0), Some(pool));

    let nobody = AccountRef {
        billing_account: AccountId(uuid::Uuid::nil()),
        workspace: WorkspaceId(uuid::Uuid::nil()),
    };
    let other = adapter.refresh(installation.id, nobody);
    assert_eq!(other, Err(AdapterError::AccountChanged));
    let unknown = InstallationId(uuid::Uuid::nil());
    assert!(adapter.inspect(unknown).is_err());
    assert!(adapter.refresh(unknown, pool.account).is_err());

    let request = || Request {
        installation: installation.id,
        pool,
        message: "fixture",
        until: UtcInstant::try_from("9999-01-01T00:00:00Z".to_owned()).unwrap(),
        timeout_ms: 1000.try_into().unwrap(),
        max_output_bytes: 1000.try_into().unwrap(),
        cancelled: &|| false,
    };
    let unsupported = Some(AdapterError::Unsupported);
    assert_eq!(adapter.execute(request()).err(), unsupported);
    assert_eq!(adapter.run_job(request()).err(), unsupported);
}
