use super::*;
use serde::Deserialize;
use time::Date;

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Start,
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttemptId(i64);

#[derive(Debug, PartialEq)]
pub struct Transition {
    pub state: State,
    pub at: UtcInstant,
    pub reason: Reason,
}

fn append(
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

impl Store {
    /// Only Ok(Some(id)) represents a new, committed reservation. A duplicate
    /// or error must stop the caller before any provider operation.
    pub fn claim(&mut self, slot: Slot, now: UtcInstant) -> Result<Option<AttemptId>> {
        let tx = self.write()?;
        if conflicts(&tx, slot, false, None)? {
            return Ok(None);
        }
        let inserted = tx.execute(
            "INSERT INTO attempts(pool,kind,slot,until_at,work_date,revision)
            VALUES(?,?,?,?,?,?) ON CONFLICT(pool,kind,slot) DO NOTHING",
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

    /// Recover attempts for the intended local workday, including after a restart.
    pub fn attempts(&self, pool: PoolId, day: Date) -> Result<Vec<AttemptId>> {
        check_version(&self.0)?;
        let mut stmt = self
            .0
            .prepare("SELECT id FROM attempts WHERE pool=? AND work_date=? ORDER BY id")?;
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

    /// Only a successful commit of Dispatching may precede a send. Terminal
    /// outcomes cannot be reopened, even by another process.
    pub fn transition(
        &mut self,
        id: AttemptId,
        next: State,
        at: UtcInstant,
        reason: Reason,
    ) -> Result<()> {
        use State::*;
        let tx = self.write()?;
        let current = tx.query_row(
            "SELECT json_quote(state) FROM transitions WHERE attempt=? ORDER BY id DESC LIMIT 1",
            [id.0],
            |r| r.get(0),
        )?;
        match (decode(current)?, next) {
            (Claimed, Dispatching) => {
                let enabled = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM attempts a
                    JOIN schedules s ON s.pool=a.pool AND a.revision=s.revision
                    JOIN preferences p ON p.scheduling=1 WHERE a.id=?)",
                    [id.0],
                    |r| r.get::<_, bool>(0),
                )?;
                if !enabled {
                    return Err(Error::Blocked);
                }
            }
            (Claimed, Skipped | Failed) | (Dispatching, Accepted | Failed | Uncertain) => {}
            _ => return Err(Error::Blocked),
        }
        append(&tx, id, next, at, reason)?;
        tx.commit()?;
        Ok(())
    }
}
