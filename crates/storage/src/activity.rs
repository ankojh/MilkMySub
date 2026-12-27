//! What Activity shows, and which reminders were claimed. Reads the ledger and
//! never changes it. Nothing here is asked before a request is sent.
use super::*;
use crate::links::{POOL, decode_pool, pool};
use serde::Deserialize;
use time::Date;

/// What became of the request of one workday.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Claimed or on its way.
    Open,
    /// The CLI took it. No new period was seen.
    Accepted,
    /// The provider showed the reset of the period that it started.
    Confirmed,
    /// It may have been sent, so it counts as sent.
    Uncertain,
    Skipped,
    Failed,
    /// Never claimed. The ledger has nothing about it.
    Blocked,
}

/// Dates are workdays, both included.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub provider: Option<ProviderId>,
    pub from: Option<String>,
    pub until: Option<String>,
    pub outcome: Option<Outcome>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub pool: PoolId,
    pub work_date: Date,
    /// None for an attempt of an older version of the app.
    pub provider: Option<ProviderId>,
    pub zone: Option<String>,
    pub planned: UtcInstant,
    /// When it was handed to the CLI, or may have been.
    pub sent: Option<UtcInstant>,
    pub outcome: Outcome,
    /// None when only the ledger knows nothing, for a blocked start.
    pub reason: Option<Reason>,
    /// A code that the caller gave to [`Store::block`].
    pub block: Option<String>,
    pub reset: Option<UtcInstant>,
    /// The kind of a queued task. None for a scheduled start.
    pub task: Option<TaskKind>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub pool: PoolId,
    pub work_date: Date,
    pub provider: ProviderId,
    pub zone: String,
    pub planned: UtcInstant,
    pub at: UtcInstant,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Remind {
    /// The time for a first message by hand.
    Start,
    /// A limit is about to reset.
    Reset,
    SignIn,
    /// The automatic request did not start.
    Blocked,
}

/// Quiet hours are start and end in local clock minutes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reminding {
    pub quiet: Option<(u16, u16)>,
    /// Whether a notification may name the CLI and the time.
    pub details: bool,
}

type Row = (
    [String; 3],
    String,
    Option<String>,
    Option<String>,
    String,
    Option<String>,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

impl Store {
    /// The newest entries first, and whether there are more than `limit`.
    pub fn activity(&self, filter: &Filter, limit: u32) -> Result<(Vec<Entry>, bool)> {
        check_version(&self.0)?;
        let mut query = self.0.prepare(&format!(
            "WITH entries AS (
                SELECT a.pool,a.work_date,a.provider,a.zone,a.slot AS planned,
                    (SELECT at FROM transitions WHERE attempt=a.id AND state='dispatching') AS sent,
                    CASE WHEN t.state IN ('claimed','dispatching') THEN 'open'
                         WHEN t.state='accepted' AND c.reset_at IS NOT NULL THEN 'confirmed'
                         ELSE t.state END AS outcome,
                    t.reason AS reason,
                    CASE WHEN t.state='skipped' THEN b.reason END AS block,
                    c.reset_at AS reset,a.id AS id,j.kind AS task
                FROM attempts a
                JOIN transitions t ON t.id=
                    (SELECT id FROM transitions WHERE attempt=a.id ORDER BY id DESC LIMIT 1)
                LEFT JOIN confirmations c ON c.attempt=a.id
                LEFT JOIN job_attempts j ON j.attempt=a.id
                LEFT JOIN blocks b ON a.kind='\"start\"' AND b.pool=a.pool
                    AND b.work_date=a.work_date
                    AND b.planned=a.slot
                UNION ALL
                SELECT pool,work_date,provider,zone,planned,NULL,'blocked',NULL,reason,NULL,0,NULL
                FROM blocks b WHERE NOT EXISTS
                    (SELECT 1 FROM attempts a WHERE a.kind='\"start\"' AND a.pool=b.pool
                     AND a.work_date=b.work_date)
             )
             SELECT {POOL},e.work_date,e.provider,e.zone,json_quote(e.planned),
                CASE WHEN e.sent IS NOT NULL THEN json_quote(e.sent) END,json_quote(e.outcome),
                e.reason,e.block,CASE WHEN e.reset IS NOT NULL THEN json_quote(e.reset) END,e.task
             FROM entries e JOIN pools p ON p.id=e.pool
             WHERE (?1 IS NULL OR e.provider=?1) AND (?2 IS NULL OR e.work_date>=?2)
                AND (?3 IS NULL OR e.work_date<=?3)
                AND (?4 IS NULL OR e.outcome=json_extract(?4,'$'))
             ORDER BY e.planned DESC,e.pool,e.id DESC LIMIT ?5"
        ))?;
        let provider = filter.provider.map(|p| encode(&p)).transpose()?;
        let outcome = filter.outcome.map(|o| encode(&o)).transpose()?;
        let one_more = i64::from(limit) + 1;
        let rows = query
            .query_map(
                params![provider, filter.from, filter.until, outcome, one_more],
                |r| {
                    Ok((
                        pool(r, 0)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                        r.get(10)?,
                        r.get(11)?,
                        r.get(12)?,
                    ))
                },
            )?
            .collect::<rusqlite::Result<Vec<Row>>>()?;
        let more = rows.len() > limit as usize;
        let entries = rows.into_iter().take(limit as usize).map(|row| {
            let (pool, day, provider, zone, planned, sent, outcome, reason, block, reset, task) =
                row;
            Ok(Entry {
                pool: decode_pool(pool)?,
                work_date: plans::date(&day)?,
                provider: provider.map(decode).transpose()?,
                zone,
                planned: decode(planned)?,
                sent: sent.map(decode).transpose()?,
                outcome: decode(outcome)?,
                reason: reason.map(decode).transpose()?,
                block,
                reset: reset.map(decode).transpose()?,
                task: task.map(decode).transpose()?,
            })
        });
        Ok((entries.collect::<Result<_>>()?, more))
    }

    /// Keeps the last reason for one workday, however often it is told.
    pub fn block(&mut self, block: &Block) -> Result<()> {
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO blocks(pool,work_date,provider,zone,planned,at,reason)
             VALUES(?,?,?,?,?,?,?) ON CONFLICT(pool,work_date) DO UPDATE SET
             provider=excluded.provider,zone=excluded.zone,planned=excluded.planned,
             at=excluded.at,reason=excluded.reason",
            params![
                key(block.pool),
                block.work_date.to_string(),
                encode(&block.provider)?,
                block.zone,
                timestamp(block.planned.value()),
                timestamp(block.at.value()),
                block.reason
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Whether the request of this workday went out, or may have.
    pub fn sent(&self, pool: PoolId, day: Date) -> Result<bool> {
        for id in self.attempts(pool, day)? {
            let last = self.history(id)?.last().map(|change| change.state);
            if !matches!(last, Some(State::Claimed | State::Skipped | State::Failed)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Only `Ok(true)` allows to show this reminder, and only once: the claim
    /// is saved first, for every copy of the app and every later launch.
    pub fn claim_reminder(
        &mut self,
        pool: PoolId,
        event: Remind,
        day: Date,
        now: UtcInstant,
    ) -> Result<bool> {
        let tx = self.write()?;
        let claimed = tx.execute(
            "INSERT INTO reminders(pool,event,work_date,at)
             VALUES(?,json_extract(?,'$'),?,?) ON CONFLICT DO NOTHING",
            params![
                key(pool),
                encode(&event)?,
                day.to_string(),
                timestamp(now.value())
            ],
        )?;
        tx.commit()?;
        Ok(claimed == 1)
    }

    pub fn reminded(&self, pool: PoolId, event: Remind, day: Date) -> Result<bool> {
        check_version(&self.0)?;
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM reminders
             WHERE pool=? AND event=json_extract(?,'$') AND work_date=?)",
            params![key(pool), encode(&event)?, day.to_string()],
            |r| r.get(0),
        )?)
    }

    pub fn reminding(&self) -> Result<Reminding> {
        check_version(&self.0)?;
        Ok(self.0.query_row(
            "SELECT quiet_start,quiet_end,reminder_details FROM preferences WHERE singleton=1",
            [],
            |r| {
                let (start, end): (Option<u16>, Option<u16>) = (r.get(0)?, r.get(1)?);
                Ok(Reminding {
                    quiet: start.zip(end),
                    details: r.get(2)?,
                })
            },
        )?)
    }

    pub fn set_reminding(&mut self, choice: Reminding) -> Result<()> {
        let tx = self.write()?;
        let sql = "UPDATE preferences SET quiet_start=?,quiet_end=?,reminder_details=?
                   WHERE singleton=1";
        let (start, end) = choice.quiet.unzip();
        if tx.execute(sql, params![start, end, choice.details])? != 1 {
            return Err(Error::Blocked);
        }
        tx.commit()?;
        Ok(())
    }

    /// Changes nothing about scheduling, unlike [`Store::set_preferences`].
    pub fn set_retention(&mut self, days: u16) -> Result<()> {
        let tx = self.write()?;
        if tx.execute("UPDATE preferences SET retention_days=?", [days])? != 1 {
            return Err(Error::Blocked);
        }
        tx.commit()?;
        Ok(())
    }
}
