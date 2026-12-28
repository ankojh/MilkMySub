//! Local storage. Errors never grant permission to dispatch.
mod activity;
mod history;
mod instance;
mod jobs;
mod ledger;
mod links;
mod plans;
mod queue;
mod setup;
pub use activity::*;
pub use history::History;
pub use instance::Instance;
pub use jobs::{MAX_RESULT, Run, TaskResult};
pub use ledger::*;
pub use links::PoolUse;
pub use mms_domain::Schedule;

use mms_domain::{Field, Meter, PoolId, ProviderId, Snapshot, UtcInstant};
pub use plans::{Plan, Saved};
pub use queue::*;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
pub use setup::{Chosen, Decided, Setup};
use std::{fs, path::Path, time::Duration};
use time::{OffsetDateTime, macros::format_description};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot access the application data directory")]
    Io(#[from] std::io::Error),
    #[error("database operation failed")]
    Database(#[from] rusqlite::Error),
    #[error("unsupported database version, update MilkMySub")]
    NewerSchema,
    #[error("invalid normalized record")]
    Invalid(#[from] serde_json::Error),
    #[error("operation blocked by current ledger or schedule state")]
    Blocked,
    #[error("the schedule was changed in the meantime")]
    Outdated,
    #[error("invalid saved record")]
    Damaged,
}
pub type Result<T> = std::result::Result<T, Error>;

/// Why the store could not open, without paths or database details.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unavailable {
    NewerVersion,
    Locked,
    DiskFull,
    Damaged,
    Inaccessible,
}

impl From<Error> for Unavailable {
    fn from(error: Error) -> Self {
        use rusqlite::ErrorCode as Code;
        use std::io::ErrorKind as Kind;
        match error {
            Error::NewerSchema => Self::NewerVersion,
            Error::Io(e) if matches!(e.kind(), Kind::StorageFull | Kind::QuotaExceeded) => {
                Self::DiskFull
            }
            Error::Database(e) => match e.sqlite_error_code() {
                Some(Code::DatabaseBusy | Code::DatabaseLocked) => Self::Locked,
                Some(Code::DiskFull) => Self::DiskFull,
                Some(Code::DatabaseCorrupt | Code::NotADatabase) => Self::Damaged,
                _ => Self::Inaccessible,
            },
            Error::Invalid(_) | Error::Damaged => Self::Damaged,
            Error::Io(_) | Error::Blocked | Error::Outdated => Self::Inaccessible,
        }
    }
}
pub struct Store(Connection);

const MIGRATIONS: &[&str] = &[
    include_str!("001.sql"),
    include_str!("002.sql"),
    include_str!("003.sql"),
    include_str!("004.sql"),
    include_str!("005.sql"),
    include_str!("006.sql"),
    include_str!("007.sql"),
    include_str!("008.sql"),
    include_str!("009.sql"),
    include_str!("010.sql"),
    include_str!("011.sql"),
];

fn migrate(db: &mut Connection, migrations: &[&str]) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: u32 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let pending = migrations
        .get(version as usize..)
        .ok_or(Error::NewerSchema)?;
    for (index, sql) in pending.iter().enumerate() {
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version + index as u32 + 1)?;
    }
    tx.commit()?;
    Ok(())
}

// Fixed-width UTC preserves chronological order, including fractional seconds.
fn timestamp(t: OffsetDateTime) -> String {
    t.format(format_description!(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:9]Z"
    ))
    .expect("format UTC")
}
fn key(pool: PoolId) -> String {
    format!(
        "{}/{}/{}",
        pool.account.billing_account.0, pool.account.workspace.0, pool.allowance.0
    )
}
fn encode(value: &impl Serialize) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}
fn decode<T: DeserializeOwned>(text: String) -> Result<T> {
    Ok(serde_json::from_str(&text)?)
}

#[derive(Debug, PartialEq)]
pub struct Preferences {
    pub scheduling: bool,
    /// Zero opts out of future samples.
    pub retention_days: u16,
}

fn check_version(db: &Connection) -> Result<()> {
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))?
        != MIGRATIONS.len() as u32
    {
        return Err(Error::NewerSchema);
    }
    Ok(())
}

/// Only typed fields cross the persistence boundary. Unassociated readings
/// cannot be attached to a billing pool or reused by a later login.
fn record(tx: &Connection, snapshot: &Snapshot) -> Result<()> {
    let installation = &snapshot.installation;
    let id = installation.id.0.to_string();
    if tx.execute(
        "INSERT INTO installations VALUES(?,?,?) ON CONFLICT(id) DO UPDATE
         SET cli_version=excluded.cli_version WHERE provider=excluded.provider",
        params![
            id,
            encode(&installation.provider)?,
            encode(&installation.cli_version)?
        ],
    )? != 1
    {
        return Err(Error::Blocked);
    }
    if let Field::Known(account) = snapshot.account {
        let owner = account.billing_account.0.to_string();
        let workspace = account.workspace.0.to_string();
        tx.execute(
            "INSERT INTO accounts VALUES(?,?,?,?) ON CONFLICT(account,workspace)
             DO UPDATE SET label=excluded.label,plan=excluded.plan",
            params![
                owner,
                workspace,
                encode(&snapshot.label)?,
                encode(&snapshot.plan)?
            ],
        )?;
        // Consent for one account never waits for its return.
        let provider = encode(&installation.provider)?;
        queue::revoke_others(tx, &provider, &owner, &workspace)?;
        let keep: bool =
            tx.query_row("SELECT retention_days>0 FROM preferences", [], |r| r.get(0))?;
        if let Field::Known(pools) = &snapshot.pools {
            for (i, pool) in pools.iter().enumerate() {
                let Some(confirmed) = snapshot.confirmed_pool(i) else {
                    continue;
                };
                let pool_key = key(confirmed);
                tx.execute(
                    "INSERT INTO pools VALUES(?,?,?,?) ON CONFLICT(id) DO NOTHING",
                    params![pool_key, owner, workspace, pool.allowance.0.to_string()],
                )?;
                tx.execute(
                    "INSERT INTO sightings VALUES(?,?) ON CONFLICT DO NOTHING",
                    params![id, pool_key],
                )?;
                ledger::confirm_reading(tx, &pool_key, &pool.meters)?;
                if keep && let Field::Known(meters) = &pool.meters {
                    let context = history::context(snapshot, pool)?;
                    for meter in meters {
                        let Field::Known(at) = meter.observed_at else {
                            continue;
                        };
                        // A status line sample is read again until a newer one arrives.
                        tx.execute(
                            "INSERT INTO observations(pool,installation,observed_at,meter,context)
                             SELECT ?1,?2,?3,?4,?5 WHERE NOT EXISTS(SELECT 1 FROM observations
                             WHERE pool=?1 AND installation=?2 AND observed_at=?3
                             AND json_extract(meter,'$.id')=json_extract(?4,'$.id'))",
                            params![pool_key, id, timestamp(at.value()), encode(meter)?, context],
                        )?;
                    }
                }
            }
        }
    }
    Ok(())
}

impl Store {
    // Another instance may have upgraded the schema since this one opened.
    fn write(&mut self) -> Result<rusqlite::Transaction<'_>> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_version(&tx)?;
        Ok(tx)
    }

    pub fn open(app_data: &Path) -> Result<Self> {
        let dir = app_data.join("storage");
        let file = dir.join("usage.sqlite3");
        fs::create_dir_all(&dir)?;
        if !dir.symlink_metadata()?.is_dir() {
            return Err(Error::Blocked);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
            // Closing a second file descriptor may release another SQLite
            // connection's POSIX locks. Never open an existing file here.
            match fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&file)
            {
                Ok(_) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if !file.symlink_metadata()?.is_file() {
                        return Err(Error::Blocked);
                    }
                    fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
                }
                Err(e) => return Err(e.into()),
            }
        }
        let mut db = Connection::open(file)?;
        db.busy_timeout(Duration::from_millis(500))?;
        db.pragma_update(None, "foreign_keys", true)?;
        db.pragma_update(None, "secure_delete", true)?;
        migrate(&mut db, MIGRATIONS)?;
        Ok(Self(db))
    }
    pub fn preferences(&self) -> Result<Preferences> {
        Ok(self.0.query_row(
            "SELECT scheduling,retention_days FROM preferences WHERE singleton=1",
            [],
            |r| {
                Ok(Preferences {
                    scheduling: r.get(0)?,
                    retention_days: r.get(1)?,
                })
            },
        )?)
    }
    pub fn close_to_tray(&self) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT close_to_tray FROM preferences WHERE singleton=1",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn set_close_to_tray(&mut self, enabled: bool) -> Result<()> {
        let tx = self.write()?;
        if tx.execute(
            "UPDATE preferences SET close_to_tray=? WHERE singleton=1",
            [enabled],
        )? != 1
        {
            return Err(Error::Blocked);
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_preferences(&mut self, p: &Preferences) -> Result<()> {
        let tx = self.write()?;
        if tx.execute(
            "UPDATE preferences SET scheduling=?,retention_days=? WHERE singleton=1",
            params![p.scheduling, p.retention_days],
        )? != 1
        {
            return Err(Error::Blocked);
        }
        tx.commit()?;
        Ok(())
    }

    pub fn record(&mut self, snapshot: &Snapshot) -> Result<()> {
        let tx = self.write()?;
        record(&tx, snapshot)?;
        tx.commit()?;
        Ok(())
    }
    pub fn recent(&self, pool: PoolId, limit: u16) -> Result<Vec<Meter>> {
        let mut query = self.0.prepare(
            "SELECT meter FROM observations WHERE pool=? ORDER BY observed_at DESC,id DESC LIMIT ?",
        )?;
        query
            .query_map(params![key(pool), limit], |r| r.get(0))?
            .map(|v| decode(v?))
            .collect()
    }
    pub fn cleanup_now(&mut self) -> Result<usize> {
        self.cleanup_before(OffsetDateTime::now_utc())
    }
    pub fn cleanup(&mut self, now: UtcInstant) -> Result<usize> {
        self.cleanup_before(now.value())
    }
    fn cleanup_before(&mut self, now: OffsetDateTime) -> Result<usize> {
        let days = self.preferences()?.retention_days;
        let cutoff = now.saturating_sub(time::Duration::days(days.into()));
        let tx = self.write()?;
        let removed = tx.execute(
            "DELETE FROM observations WHERE id IN
            (SELECT id FROM observations WHERE observed_at < ? ORDER BY observed_at LIMIT 500)",
            [timestamp(cutoff)],
        )?;
        let blocks = tx.execute("DELETE FROM blocks WHERE at < ?", [timestamp(cutoff)])?;
        // The user chooses another time for these.
        let days: i64 = tx.query_row("SELECT result_days FROM queue_settings", [], |r| r.get(0))?;
        let cutoff = now.saturating_sub(time::Duration::days(days));
        let results = tx.execute(
            "DELETE FROM queue_results WHERE at < ?",
            [timestamp(cutoff)],
        )?;
        tx.commit()?;
        Ok(removed + blocks + results)
    }
    /// Clears readings and reasons for blocked starts. Requests and reminders
    /// stay: they are what prevents a second one for the same workday. Queued
    /// tasks, their input and their results are not history. The user removes
    /// those.
    pub fn clear_history(&mut self, provider: ProviderId) -> Result<usize> {
        let tx = self.write()?;
        let removed = tx.execute(
            "DELETE FROM observations WHERE installation IN
            (SELECT id FROM installations WHERE provider=?)",
            [encode(&provider)?],
        )?;
        let blocks = tx.execute("DELETE FROM blocks WHERE provider=?", [encode(&provider)?])?;
        tx.commit()?;
        Ok(removed + blocks)
    }
    /// Only hours and message. Such a schedule is incomplete and starts
    /// nothing by itself. The window saves with [`Store::save_plan`].
    pub fn save_schedule(
        &mut self,
        pool: PoolId,
        s: &Schedule,
        message: Option<&str>,
    ) -> Result<()> {
        let tx = self.write()?;
        let id = key(pool);
        if tx.execute(
            "INSERT INTO schedules VALUES(?,?,?,?,?,?) ON CONFLICT(pool) DO UPDATE SET
            revision=excluded.revision,zone=excluded.zone,weekdays=excluded.weekdays,
            start_minute=excluded.start_minute,end_minute=excluded.end_minute
            WHERE excluded.revision>schedules.revision",
            params![
                id,
                s.revision,
                s.zone,
                s.weekdays,
                s.start_minute,
                s.end_minute
            ],
        )? != 1
        {
            return Err(Error::Blocked);
        }
        tx.execute("DELETE FROM plans WHERE pool=?", [&id])?;
        tx.execute("DELETE FROM messages WHERE pool=?", [&id])?;
        if let Some(body) = message {
            tx.execute("INSERT INTO messages VALUES(?,?)", params![id, body])?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn schedule(&self, pool: PoolId) -> Result<Option<Schedule>> {
        Ok(self
            .0
            .query_row(
                "SELECT revision,zone,weekdays,start_minute,end_minute FROM schedules WHERE pool=?",
                [key(pool)],
                |r| {
                    Ok(Schedule {
                        revision: r.get(0)?,
                        zone: r.get(1)?,
                        weekdays: r.get(2)?,
                        start_minute: r.get(3)?,
                        end_minute: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }
    pub fn message(&self, pool: PoolId) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row("SELECT body FROM messages WHERE pool=?", [key(pool)], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// Commit the pause first so a failed wipe cannot resume scheduled work.
    pub fn reset(&mut self) -> Result<()> {
        let pause = self.write()?;
        pause.execute("UPDATE preferences SET scheduling=0", [])?;
        pause.commit()?;
        let tx = self.write()?;
        if tx.query_row("SELECT scheduling FROM preferences", [], |r| {
            r.get::<_, bool>(0)
        })? {
            return Err(Error::Blocked);
        }
        tx.execute_batch("DELETE FROM queue_tasks; DELETE FROM queue_settings; INSERT INTO queue_settings(singleton) VALUES(1);
            DELETE FROM attempts; DELETE FROM blocks; DELETE FROM reminders; DELETE FROM observations; DELETE FROM messages;
            DELETE FROM plans; DELETE FROM schedules; DELETE FROM links; DELETE FROM sightings; DELETE FROM pools; DELETE FROM accounts; DELETE FROM installations;
            DELETE FROM connections; UPDATE preferences SET retention_days=30,setup_finished=0,close_to_tray=0,
            quiet_start=NULL,quiet_end=NULL,reminder_details=0;")?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
