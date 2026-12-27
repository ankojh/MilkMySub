//! The runs of queued tasks. They share the ledger and the lock of a pool with
//! scheduled starts. Everything that keeps a task from running twice is here.
use super::*;
use crate::ledger::{advance, open};
use mms_domain::same_period;
use time::Date;

/// The largest result that is kept, in bytes.
pub const MAX_RESULT: usize = 64 * 1024;

/// One run that is about to start.
#[derive(Clone, Copy, Debug)]
pub struct Run<'a> {
    pub task: i64,
    /// The approval that the caller has compared with the input.
    pub digest: &'a str,
    pub job: TaskJob,
    /// The reset of the period that runs now.
    pub reset: UtcInstant,
    /// When it has to be over.
    pub until: UtcInstant,
    pub work_date: Date,
    pub zone: &'a str,
}

/// What a model wrote. It has no debug output, and only the view of one result
/// may show it.
#[derive(Clone, PartialEq, Serialize)]
pub struct TaskResult {
    pub at: UtcInstant,
    /// Whether the end is missing.
    pub cut: bool,
    pub text: String,
}

/// Whether the user still wants exactly this, as the store knows it.
fn wanted(tx: &Connection, run: &Run<'_>) -> Result<bool> {
    let TaskJob {
        kind,
        provider,
        pool,
        minutes,
    } = run.job;
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM queue_tasks
         JOIN queue_settings s ON s.enabled=1 JOIN preferences p ON p.scheduling=1
         WHERE id=? AND approved=? AND paused=0 AND cancelled=0 AND outcome IS NULL
         AND kind=? AND provider=? AND pool=? AND minutes=?)",
        params![
            run.task,
            run.digest,
            encode(&kind)?,
            encode(&provider)?,
            key(pool),
            minutes
        ],
        |r| r.get(0),
    )?)
}

fn last_reset(db: &Connection, pool: PoolId) -> Result<Option<UtcInstant>> {
    let found: Option<String> = db
        .query_row(
            "SELECT json_quote(j.reset_at) FROM job_attempts j JOIN attempts a ON a.id=j.attempt
             WHERE a.pool=? AND NOT EXISTS
                (SELECT 1 FROM transitions WHERE attempt=a.id AND state='skipped')
             ORDER BY j.reset_at DESC LIMIT 1",
            [key(pool)],
            |r| r.get(0),
        )
        .optional()?;
    found.map(decode).transpose()
}

impl Store {
    /// The reset of the last period in which this pool had a run, whatever
    /// became of it.
    pub fn last_job_reset(&self, pool: PoolId) -> Result<Option<UtcInstant>> {
        check_version(&self.0)?;
        last_reset(&self.0, pool)
    }

    /// Whether a scheduled start is being worked on for this pool.
    pub fn start_is_open(&self, pool: PoolId) -> Result<bool> {
        check_version(&self.0)?;
        open(&self.0, pool, Action::Start)
    }

    /// Whether a queued task uses this pool. A start waits until it has ended.
    pub fn job_is_open(&self, pool: PoolId) -> Result<bool> {
        check_version(&self.0)?;
        open(&self.0, pool, Action::Job)
    }

    /// Reserves the pool and the period. Only `Ok(Some(_))` is a reservation.
    /// Everything else must stop the caller before the CLI runs.
    pub fn claim_job(&mut self, run: &Run<'_>, now: UtcInstant) -> Result<Option<AttemptId>> {
        let tx = self.write()?;
        let pool = run.job.pool;
        let used = last_reset(&tx, pool)?.is_some_and(|last| same_period(last, run.reset));
        if used
            || !wanted(&tx, run)?
            || open(&tx, pool, Action::Start)?
            || open(&tx, pool, Action::Job)?
        {
            return Ok(None);
        }
        let inserted = tx.execute(
            "INSERT INTO attempts(pool,kind,slot,until_at,work_date,revision,provider,zone)
             VALUES(?,?,?,?,?,0,?,?) ON CONFLICT(pool,kind,slot) DO NOTHING",
            params![
                key(pool),
                encode(&Action::Job)?,
                timestamp(now.value()),
                timestamp(run.until.value()),
                run.work_date.to_string(),
                encode(&run.job.provider)?,
                run.zone
            ],
        )?;
        if inserted == 0 {
            return Ok(None);
        }
        let id = AttemptId::last(&tx);
        tx.execute(
            "INSERT INTO job_attempts VALUES(?,?,?,?)",
            params![
                id.number(),
                run.task,
                encode(&run.job.kind)?,
                timestamp(run.reset.value())
            ],
        )?;
        ledger::append(&tx, id, State::Claimed, now, Reason::Reserved)?;
        tx.commit()?;
        Ok(Some(id))
    }

    /// Only `Ok` may precede the CLI. From here on the task has an outcome.
    pub fn dispatch_job(&mut self, id: AttemptId, run: &Run<'_>, at: UtcInstant) -> Result<()> {
        let tx = self.write()?;
        if !wanted(&tx, run)? {
            return Err(Error::Blocked);
        }
        advance(&tx, id, State::Dispatching, at, Reason::Approved)?;
        let sql = "UPDATE queue_tasks SET outcome='uncertain' WHERE id=?";
        if tx.execute(sql, [run.task])? != 1 {
            return Err(Error::Blocked);
        }
        Ok(tx.commit()?)
    }

    /// Saves what became of a run. Its approval is used up. The result is kept
    /// only if the user has not removed the task in the meantime.
    pub fn finish_job(
        &mut self,
        id: AttemptId,
        task: i64,
        state: State,
        reason: Reason,
        at: UtcInstant,
        result: Option<&TaskResult>,
    ) -> Result<()> {
        let tx = self.write()?;
        advance(&tx, id, state, at, reason)?;
        let known = tx.execute(
            "UPDATE queue_tasks SET outcome=json_extract(?,'$'),approved=NULL WHERE id=?",
            params![encode(&state)?, task],
        )?;
        if let (1, Some(result)) = (known, result) {
            tx.execute(
                "INSERT INTO queue_results(task,at,cut,body) VALUES(?,?,?,?)",
                params![task, timestamp(result.at.value()), result.cut, result.text],
            )?;
        }
        Ok(tx.commit()?)
    }

    /// The only way to read what a model wrote.
    pub fn task_result(&self, task: i64) -> Result<Option<TaskResult>> {
        check_version(&self.0)?;
        let found = self.0.query_row(
            "SELECT json_quote(at),cut,body FROM queue_results WHERE task=?",
            [task],
            |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?)),
        );
        let found = found.optional()?;
        found
            .map(|(at, cut, text)| {
                let at = decode(at)?;
                Ok(TaskResult { at, cut, text })
            })
            .transpose()
    }
}
