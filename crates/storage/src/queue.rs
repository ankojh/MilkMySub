//! The optional queue: its own switch, its tasks, and the input that the user
//! selected for each one. Usage logs, Activity and the report never read this.
use super::*;
use serde::Deserialize;

/// The largest input of one task, in bytes.
pub const MAX_INPUT: usize = 64 * 1024;
/// The longest time limit of one task, in minutes.
pub const MAX_TASK_MINUTES: u16 = 30;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    ReviewDiff,
    SummarizeReport,
    DraftTestPlan,
}

/// How a task has ended. It never runs again.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskOutcome {
    Accepted,
    /// It was given up before the CLI could send it.
    Failed,
    /// It may have been sent. Also while it runs.
    Uncertain,
}

/// When a task may use an allowance. Percentages are what has to be left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds {
    /// Less than this until the reset.
    pub reset_minutes: u16,
    /// More than this of the short limit.
    pub short_left: u8,
    /// At least this without the user.
    pub idle_minutes: u16,
    /// More than this of the weekly limit, and of every other longer one.
    pub long_left: u8,
    /// How long the app keeps a result.
    pub result_days: u8,
}

/// A task without its input. A change of any of this ends the approval.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TaskJob {
    pub kind: TaskKind,
    pub provider: ProviderId,
    pub pool: PoolId,
    pub minutes: u16,
}

/// It has no debug output, because it holds the user's data.
#[derive(Clone, PartialEq)]
pub struct TaskInput {
    /// The name without a folder. Only for the window.
    pub file: String,
    pub body: String,
}

#[derive(Clone, PartialEq)]
pub struct QueueTask {
    pub id: i64,
    pub job: TaskJob,
    pub input: TaskInput,
    /// The digest that the user agreed to. The caller compares it.
    pub approved: Option<String>,
    pub paused: bool,
    pub cancelled: bool,
    pub outcome: Option<TaskOutcome>,
    pub has_result: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TaskChange {
    Up,
    Down,
    Pause,
    Resume,
    /// Ends the approval and keeps the task.
    Cancel,
    /// Deletes the task with its input and result.
    Remove,
    DeleteResult,
}

/// Ends the approvals of a CLI, because the user revoked it or chose another.
pub(super) fn revoke(tx: &Connection, provider: &str) -> Result<()> {
    let sql = "UPDATE queue_tasks SET approved=NULL WHERE provider=?";
    tx.execute(sql, [provider])?;
    Ok(())
}

/// Ends the approvals of a CLI for every account except the one it shows now.
pub(super) fn revoke_others(
    tx: &Connection,
    provider: &str,
    account: &str,
    workspace: &str,
) -> Result<()> {
    tx.execute(
        "UPDATE queue_tasks SET approved=NULL WHERE provider=? AND pool NOT IN
         (SELECT id FROM pools WHERE account=? AND workspace=?)",
        [provider, account, workspace],
    )?;
    Ok(())
}

/// A task that is gone was changed in the meantime.
fn one(changed: usize) -> Result<()> {
    if changed == 1 {
        Ok(())
    } else {
        Err(Error::Outdated)
    }
}

impl Store {
    /// Whether the queue is on, and its thresholds.
    pub fn queue_settings(&self) -> Result<(bool, Thresholds)> {
        check_version(&self.0)?;
        Ok(self.0.query_row(
            "SELECT enabled,reset_minutes,short_left,idle_minutes,long_left,result_days
             FROM queue_settings",
            [],
            |r| {
                let thresholds = Thresholds {
                    reset_minutes: r.get(1)?,
                    short_left: r.get(2)?,
                    idle_minutes: r.get(3)?,
                    long_left: r.get(4)?,
                    result_days: r.get(5)?,
                };
                Ok((r.get(0)?, thresholds))
            },
        )?)
    }

    /// The only way to switch the queue on. Off ends every approval.
    pub fn switch_queue(&mut self, on: bool) -> Result<()> {
        let tx = self.write()?;
        one(tx.execute("UPDATE queue_settings SET enabled=?", [on])?)?;
        if !on {
            tx.execute("UPDATE queue_tasks SET approved=NULL", [])?;
        }
        Ok(tx.commit()?)
    }

    pub fn set_thresholds(&mut self, t: &Thresholds) -> Result<()> {
        let tx = self.write()?;
        one(tx.execute(
            "UPDATE queue_settings SET reset_minutes=?,short_left=?,idle_minutes=?,long_left=?,
             result_days=?",
            params![
                t.reset_minutes,
                t.short_left,
                t.idle_minutes,
                t.long_left,
                t.result_days
            ],
        )?)?;
        Ok(tx.commit()?)
    }

    /// In the order in which they are considered.
    pub fn queue_tasks(&self) -> Result<Vec<QueueTask>> {
        check_version(&self.0)?;
        let mut query = self.0.prepare(&format!(
            "SELECT {},t.id,t.kind,t.provider,t.minutes,i.file,i.body,t.approved,t.paused,
                    t.cancelled,EXISTS(SELECT 1 FROM queue_results WHERE task=t.id),
                    CASE WHEN t.outcome IS NOT NULL THEN json_quote(t.outcome) END
             FROM queue_tasks t JOIN pools p ON p.id=t.pool JOIN queue_inputs i ON i.task=t.id
             ORDER BY t.place,t.id",
            links::POOL
        ))?;
        let rows = query.query_map([], |r| {
            let (kind, provider): (String, String) = (r.get(4)?, r.get(5)?);
            let input = TaskInput {
                file: r.get(7)?,
                body: r.get(8)?,
            };
            let state = (r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?);
            let outcome: Option<String> = r.get(13)?;
            let job = (kind, provider, r.get(6)?);
            Ok((links::pool(r, 0)?, r.get(3)?, job, input, state, outcome))
        })?;
        rows.map(|row| {
            let (pool, id, (kind, provider, minutes), input, state, outcome) = row?;
            let (approved, paused, cancelled, has_result) = state;
            Ok(QueueTask {
                id,
                job: TaskJob {
                    kind: decode(kind)?,
                    provider: decode(provider)?,
                    pool: links::decode_pool(pool)?,
                    minutes,
                },
                input,
                approved,
                paused,
                cancelled,
                outcome: outcome.map(decode).transpose()?,
                has_result,
            })
        })
        .collect()
    }

    /// Puts it last, without an approval.
    pub fn add_task(&mut self, job: &TaskJob, input: &TaskInput) -> Result<i64> {
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO queue_tasks(place,kind,provider,pool,minutes)
             SELECT coalesce(max(place),0)+1,?,?,?,? FROM queue_tasks",
            params![
                encode(&job.kind)?,
                encode(&job.provider)?,
                key(job.pool),
                job.minutes
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO queue_inputs VALUES(?,?,?)",
            params![id, input.file, input.body],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// Ends the approval, also when nothing is different. A task that has run
    /// stays as it was.
    pub fn edit_task(&mut self, id: i64, job: &TaskJob) -> Result<()> {
        let tx = self.write()?;
        one(tx.execute(
            "UPDATE queue_tasks SET kind=?,provider=?,pool=?,minutes=?,approved=NULL
             WHERE id=? AND outcome IS NULL",
            params![
                encode(&job.kind)?,
                encode(&job.provider)?,
                key(job.pool),
                job.minutes,
                id
            ],
        )?)?;
        Ok(tx.commit()?)
    }

    /// Ends the approval, also when the text is the same.
    pub fn replace_input(&mut self, id: i64, input: &TaskInput) -> Result<()> {
        let tx = self.write()?;
        one(tx.execute(
            "UPDATE queue_inputs SET file=?,body=? WHERE task=?",
            params![input.file, input.body, id],
        )?)?;
        let sql = "UPDATE queue_tasks SET approved=NULL WHERE id=? AND outcome IS NULL";
        one(tx.execute(sql, [id])?)?;
        Ok(tx.commit()?)
    }

    /// The caller has checked that the digest is that of the task now. Nothing
    /// is approved while the queue is off, and no task that has run.
    pub fn approve_task(&mut self, id: i64, digest: &str) -> Result<()> {
        let tx = self.write()?;
        one(tx.execute(
            "UPDATE queue_tasks SET approved=?,cancelled=0 WHERE id=? AND outcome IS NULL
             AND (SELECT enabled FROM queue_settings)=1",
            params![digest, id],
        )?)?;
        Ok(tx.commit()?)
    }

    pub fn change_task(&mut self, id: i64, change: TaskChange) -> Result<()> {
        let tx = self.write()?;
        let run = |sql: &str| one(tx.execute(sql, [id])?);
        match change {
            TaskChange::Pause => run("UPDATE queue_tasks SET paused=1 WHERE id=?")?,
            TaskChange::Resume => run("UPDATE queue_tasks SET paused=0 WHERE id=?")?,
            TaskChange::Cancel => {
                run("UPDATE queue_tasks SET cancelled=1,approved=NULL WHERE id=?")?;
            }
            TaskChange::Remove => run("DELETE FROM queue_tasks WHERE id=?")?,
            TaskChange::DeleteResult => run("DELETE FROM queue_results WHERE task=?")?,
            TaskChange::Up | TaskChange::Down => {
                let mut query = tx.prepare("SELECT id FROM queue_tasks ORDER BY place,id")?;
                let ids = query.query_map([], |r| r.get(0))?;
                let mut ids = ids.collect::<rusqlite::Result<Vec<i64>>>()?;
                let at = ids.iter().position(|other| *other == id);
                let at = at.ok_or(Error::Outdated)?;
                let to = match change {
                    TaskChange::Up => at.saturating_sub(1),
                    _ => (at + 1).min(ids.len() - 1),
                };
                ids.swap(at, to);
                for (place, id) in ids.iter().enumerate() {
                    let sql = "UPDATE queue_tasks SET place=? WHERE id=?";
                    tx.execute(sql, params![place as i64, id])?;
                }
            }
        }
        Ok(tx.commit()?)
    }
}
