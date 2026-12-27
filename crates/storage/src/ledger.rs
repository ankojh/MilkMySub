use super::*;
use crate::links::{POOL, decode_pool, pool};
use mms_domain::{Freshness, Period, Rule, Window};
use serde::Deserialize;
use time::Date;

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Start,
    /// A queued task. Only [`Store::claim_job`] makes one.
    Job,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Claimed,
    Dispatching,
    Accepted,
    Skipped,
    Failed,
    Uncertain,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Reserved,
    Approved,
    Paused,
    Ineligible,
    Expired,
    ProviderAccepted,
    ProviderRejected,
    NotSent,
    Interrupted,
    UnknownDelivery,
    /// Someone used the computer, or nobody can tell. Only for a queued task.
    UserReturned,
}

#[derive(Debug, Clone, Copy)]
pub struct Slot {
    pub pool: PoolId,
    pub kind: Action,
    pub start: UtcInstant,
    /// Exclusive end of the interval protected across schedule revisions.
    pub until: UtcInstant,
    pub revision: u32,
    pub work_date: Date,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct AttemptId(i64);

impl AttemptId {
    pub(crate) fn last(db: &Connection) -> Self {
        Self(db.last_insert_rowid())
    }
    pub(crate) fn number(self) -> i64 {
        self.0
    }
}

#[derive(Debug, PartialEq)]
pub struct Transition {
    pub state: State,
    pub at: UtcInstant,
    pub reason: Reason,
}

pub(crate) fn append(
    db: &Connection,
    id: AttemptId,
    state: State,
    at: UtcInstant,
    reason: Reason,
) -> Result<()> {
    db.execute(
        "INSERT INTO transitions(attempt,state,at,reason) VALUES(?,json_extract(?,'$'),?,?)",
        params![
            id.0,
            encode(&state)?,
            timestamp(at.value()),
            encode(&reason)?
        ],
    )?;
    Ok(())
}

// Claims check every revision and the intended workday under the write lock.
// The narrower read-only query is for explaining overlaps after schedule edits.
fn conflicts(
    db: &Connection,
    slot: Slot,
    prior_only: bool,
    own: Option<AttemptId>,
) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM attempts a WHERE pool=?1 AND kind=?2
            AND (NOT ?3 OR revision<>?4) AND a.id IS NOT ?8
            AND ((NOT ?3 AND work_date=?5) OR (slot<?6 AND until_at>?7))
            AND (SELECT state FROM transitions WHERE attempt=a.id ORDER BY id DESC LIMIT 1)
                IN ('claimed','dispatching','accepted','uncertain'))",
        params![
            key(slot.pool),
            encode(&slot.kind)?,
            prior_only,
            slot.revision,
            slot.work_date.to_string(),
            timestamp(slot.until.value()),
            timestamp(slot.start.value()),
            own.map(|id| id.0)
        ],
        |r| r.get(0),
    )?)
}

/// Whether an attempt of this kind has not ended yet.
pub(crate) fn open(db: &Connection, pool: PoolId, kind: Action) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM attempts a WHERE pool=? AND kind=?
         AND (SELECT state FROM transitions WHERE attempt=a.id ORDER BY id DESC LIMIT 1)
            IN ('claimed','dispatching'))",
        params![key(pool), encode(&kind)?],
        |r| r.get(0),
    )?)
}

/// Terminal outcomes cannot be reopened, even by another process.
pub(crate) fn advance(
    tx: &Connection,
    id: AttemptId,
    next: State,
    at: UtcInstant,
    reason: Reason,
) -> Result<()> {
    use State::*;
    let current = tx.query_row(
        "SELECT json_quote(state) FROM transitions WHERE attempt=? ORDER BY id DESC LIMIT 1",
        [id.0],
        |r| r.get(0),
    )?;
    match (decode(current)?, next) {
        (Claimed, Dispatching | Skipped | Failed)
        | (Dispatching, Accepted | Failed | Uncertain) => {}
        _ => return Err(Error::Blocked),
    }
    append(tx, id, next, at, reason)
}

/// How far a provider's clock and rounding may differ from ours.
const TOLERANCE: time::Duration = time::Duration::minutes(1);

/// Records the reset of the period that an accepted request started, once a
/// later reading shows it. Only a period that began while the request ran can
/// be that one. This says nothing about an uncertain request and sends nothing.
pub(super) fn confirm_reading(
    db: &Connection,
    pool: &str,
    meters: &Field<Vec<Meter>>,
) -> Result<()> {
    let Field::Known(meters) = meters else {
        return Ok(());
    };
    let mut short = meters
        .iter()
        .filter(|meter| meter.period == Field::Known(Period::Short));
    let (Some(meter), None) = (short.next(), short.next()) else {
        return Ok(());
    };
    let (Field::Known(seen), Field::Known(reset), Field::Known(length)) =
        (&meter.observed_at, &meter.reset_at, &meter.duration_seconds)
    else {
        return Ok(());
    };
    let running = matches!(meter.window(), Window::Active | Window::Exhausted);
    if meter.freshness != Freshness::Fresh
        || meter.rule != Field::Known(Rule::FirstUse)
        || !running
        || reset.value() <= seen.value()
    {
        return Ok(());
    }
    let began = reset
        .value()
        .saturating_sub(time::Duration::seconds(length.get().into()));
    db.execute(
        "INSERT INTO confirmations(attempt,reset_at)
         SELECT a.id,?1 FROM attempts a
         JOIN transitions sent ON sent.attempt=a.id AND sent.state='dispatching'
         JOIN transitions done ON done.attempt=a.id AND done.state='accepted'
         WHERE a.kind='\"start\"' AND a.pool=?2 AND done.at<=?3 AND sent.at<=?4 AND done.at>=?5
         ON CONFLICT DO NOTHING",
        params![
            timestamp(reset.value()),
            pool,
            timestamp(seen.value()),
            timestamp(began.saturating_add(TOLERANCE)),
            timestamp(began.saturating_sub(TOLERANCE)),
        ],
    )?;
    Ok(())
}

impl Store {
    /// Closes what a crash or exit left open: a claim was never sent, and
    /// nobody knows about an interrupted dispatch, which keeps counting as
    /// sent. Only for the one running app, before it starts any work. A
    /// second copy would close live claims of the first.
    pub fn reconcile(&mut self, now: UtcInstant) -> Result<Vec<(AttemptId, PoolId, State)>> {
        let tx = self.write()?;
        let open = tx
            .prepare(&format!(
                "SELECT a.id,t.state='claimed',{POOL} FROM attempts a
                 JOIN pools p ON p.id=a.pool JOIN transitions t ON t.id=
                    (SELECT id FROM transitions WHERE attempt=a.id ORDER BY id DESC LIMIT 1)
                 WHERE t.state IN ('claimed','dispatching') ORDER BY a.id"
            ))?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, pool(row, 2)?)))?
            .collect::<rusqlite::Result<Vec<(i64, bool, _)>>>()?;
        let mut closed = vec![];
        for (id, claimed, pool) in open {
            let state = if claimed {
                State::Skipped
            } else {
                State::Uncertain
            };
            append(&tx, AttemptId(id), state, now, Reason::Interrupted)?;
            // A queued task is over also when it was only claimed. One that was
            // dispatched has its outcome since then.
            tx.execute(
                "UPDATE queue_tasks SET outcome='failed' WHERE outcome IS NULL
                 AND id=(SELECT task FROM job_attempts WHERE attempt=?)",
                [id],
            )?;
            closed.push((AttemptId(id), decode_pool(pool)?, state));
        }
        let sql = "UPDATE queue_tasks SET approved=NULL WHERE outcome IS NOT NULL";
        tx.execute(sql, [])?;
        tx.commit()?;
        Ok(closed)
    }

    /// The reset that the provider named in its answer to an accepted request.
    pub fn confirm(&mut self, id: AttemptId, reset: UtcInstant) -> Result<()> {
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO confirmations(attempt,reset_at)
             SELECT attempt,?2 FROM transitions WHERE attempt=?1 AND state='accepted'
             ON CONFLICT DO NOTHING",
            params![id.0, timestamp(reset.value())],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The confirmed reset of an accepted request, if the provider showed one.
    pub fn confirmed_reset(&self, id: AttemptId) -> Result<Option<UtcInstant>> {
        check_version(&self.0)?;
        let found = self.0.query_row(
            "SELECT json_quote(reset_at) FROM confirmations WHERE attempt=?",
            [id.0],
            |row| row.get(0),
        );
        found.optional()?.map(decode).transpose()
    }

    /// Only Ok(Some(id)) represents a new, committed reservation. A duplicate
    /// or error must stop the caller before any provider operation. `Blocked`
    /// means that a queued task still uses this pool, and nothing was saved.
    pub fn claim(&mut self, slot: Slot, now: UtcInstant) -> Result<Option<AttemptId>> {
        let tx = self.write()?;
        if slot.kind != Action::Start || open(&tx, slot.pool, Action::Job)? {
            return Err(Error::Blocked);
        }
        if conflicts(&tx, slot, false, None)? {
            return Ok(None);
        }
        let inserted = tx.execute(
            "INSERT INTO attempts(pool,kind,slot,until_at,work_date,revision,provider,zone)
            VALUES(?1,?2,?3,?4,?5,?6,(SELECT provider FROM plans WHERE pool=?1),
            (SELECT zone FROM schedules WHERE pool=?1)) ON CONFLICT(pool,kind,slot) DO NOTHING",
            params![
                key(slot.pool),
                encode(&slot.kind)?,
                timestamp(slot.start.value()),
                timestamp(slot.until.value()),
                slot.work_date.to_string(),
                slot.revision
            ],
        )?;
        if inserted == 0 {
            return Ok(None);
        }
        let id = AttemptId(tx.last_insert_rowid());
        append(&tx, id, State::Claimed, now, Reason::Reserved)?;
        tx.commit()?;
        Ok(Some(id))
    }

    /// Includes unresolved claims and interrupted dispatches. Skipped and
    /// definitely unsent attempts do not cover a different slot.
    pub fn overlaps_prior_revision(&self, slot: Slot) -> Result<bool> {
        check_version(&self.0)?;
        conflicts(&self.0, slot, true, None)
    }

    /// Whether an attempt already covers this slot or its workday, so that no
    /// other message may go out. One with an unknown outcome counts as sent,
    /// and this exact slot is never tried twice.
    /// `own` is the caller's claim for this slot, if it has one. This only
    /// explains and rechecks: what prevents a second send is [`Store::claim`].
    pub fn taken(&self, slot: Slot, own: Option<AttemptId>) -> Result<bool> {
        check_version(&self.0)?;
        let same: bool = self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM attempts
            WHERE pool=? AND kind=? AND slot=? AND id IS NOT ?)",
            params![
                key(slot.pool),
                encode(&slot.kind)?,
                timestamp(slot.start.value()),
                own.map(|id| id.0)
            ],
            |r| r.get(0),
        )?;
        Ok(same || conflicts(&self.0, slot, false, own)?)
    }

    /// Recover the starts for the intended local workday, including after a restart.
    pub fn attempts(&self, pool: PoolId, day: Date) -> Result<Vec<AttemptId>> {
        check_version(&self.0)?;
        let mut stmt = self.0.prepare(
            "SELECT id FROM attempts WHERE kind='\"start\"' AND pool=? AND work_date=? ORDER BY id",
        )?;
        Ok(stmt
            .query_map(params![key(pool), day.to_string()], |row| {
                Ok(AttemptId(row.get(0)?))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn history(&self, id: AttemptId) -> Result<Vec<Transition>> {
        check_version(&self.0)?;
        let mut stmt = self.0.prepare(
            "SELECT json_quote(state),json_quote(at),reason
             FROM transitions WHERE attempt=? ORDER BY id",
        )?;
        stmt.query_map([id.0], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .map(|row| {
                let (state, at, reason) = row?;
                Ok(Transition {
                    state: decode(state)?,
                    at: decode(at)?,
                    reason: decode(reason)?,
                })
            })
            .collect()
    }

    /// Only a successful commit of Dispatching may precede a send. A queued task
    /// gets there only with [`Store::dispatch_job`].
    pub fn transition(
        &mut self,
        id: AttemptId,
        next: State,
        at: UtcInstant,
        reason: Reason,
    ) -> Result<()> {
        let tx = self.write()?;
        if next == State::Dispatching {
            let enabled = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM attempts a
                JOIN schedules s ON s.pool=a.pool AND a.revision=s.revision
                JOIN preferences p ON p.scheduling=1 WHERE a.kind='\"start\"' AND a.id=?)",
                [id.0],
                |r| r.get::<_, bool>(0),
            )?;
            if !enabled {
                return Err(Error::Blocked);
            }
        }
        advance(&tx, id, next, at, reason)?;
        tx.commit()?;
        Ok(())
    }
}
