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
