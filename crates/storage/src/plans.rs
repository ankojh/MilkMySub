//! Complete schedules. Every change is one transaction with one new revision.
use super::*;
use mms_domain::Message;
use std::num::NonZeroU16;
use time::Date;

/// All that the user chose for one subscription, except its message.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Whose CLI sends.
    pub provider: ProviderId,
    /// Start and end, in local clock minutes.
    pub breaks: Vec<(u16, u16)>,
    /// Workdays on which the user does not work.
    pub days_off: Vec<Date>,
    /// None for the time that the planner finds.
    pub request_minute: Option<u16>,
    pub active_minutes: Option<NonZeroU16>,
    pub reserve: u8,
    pub reminder: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub pool: PoolId,
    pub schedule: Schedule,
    pub message: Option<Message>,
    /// None for an incomplete schedule of an older version.
    pub plan: Option<Plan>,
    /// The one workday whose request the user skips.
    pub skipped: Option<Date>,
    /// The revision that the user last confirmed for automatic sending.
    pub confirmed: Option<u32>,
}

impl Saved {
    /// Whether the user confirmed exactly this. Not yet permission to send.
    pub fn enabled(&self) -> bool {
        self.plan.is_some()
            && self.message.is_some()
            && self.confirmed == Some(self.schedule.revision)
    }
}

const DATE: &[time::format_description::BorrowedFormatItem<'_>] =
    format_description!("[year]-[month]-[day]");

pub(super) fn date(text: &str) -> Result<Date> {
    Date::parse(text, DATE).map_err(|_| Error::Damaged)
}

fn next(revision: u32) -> Result<u32> {
    revision.checked_add(1).ok_or(Error::Blocked)
}

/// Checks that `base` is still what is saved, and gives it the next revision.
/// The rows that belong to it follow in the same transaction.
fn revise(tx: &Connection, pool: &str, base: u32) -> Result<u32> {
    let next = next(base)?;
    let sql = "UPDATE schedules SET revision=? WHERE pool=? AND revision=?";
    if tx.execute(sql, params![next, pool, base])? != 1 {
        return Err(Error::Outdated);
    }
    Ok(next)
}

/// For changes to a complete schedule that leave a confirmation as it was.
fn carry(tx: &Connection, pool: &str, base: u32, next: u32) -> Result<()> {
    let sql = "UPDATE plans SET confirmed=? WHERE pool=? AND confirmed=?";
    tx.execute(sql, params![next, pool, base])?;
    Ok(())
}

type Columns = (String, String, String, Option<u16>, Option<NonZeroU16>, u8);

fn read(db: &Connection, only: Option<&str>) -> Result<Vec<Saved>> {
    let mut query = db.prepare(&format!(
        "SELECT {},s.revision,s.zone,s.weekdays,s.start_minute,s.end_minute,m.body,
                n.provider,n.breaks,n.days_off,n.request_minute,n.active_minutes,n.reserve,
                n.reminder,n.skipped,n.confirmed
         FROM schedules s JOIN pools p ON p.id=s.pool LEFT JOIN messages m ON m.pool=s.pool
         LEFT JOIN plans n ON n.pool=s.pool WHERE ?1 IS NULL OR s.pool=?1 ORDER BY s.pool",
        links::POOL
    ))?;
    let rows = query.query_map([only], |r| {
        let schedule = Schedule {
            revision: r.get(3)?,
            zone: r.get(4)?,
            weekdays: r.get(5)?,
            start_minute: r.get(6)?,
            end_minute: r.get(7)?,
        };
        let body: Option<String> = r.get(8)?;
        let columns: Option<Columns> = match r.get(9)? {
            Some(provider) => Some((
                provider,
                r.get(10)?,
                r.get(11)?,
                r.get(12)?,
                r.get(13)?,
                r.get(14)?,
            )),
            None => None,
        };
        let reminder: Option<bool> = r.get(15)?;
        let skipped: Option<String> = r.get(16)?;
        let confirmed = r.get(17)?;
        let rest = (reminder, skipped, confirmed);
        Ok((links::pool(r, 0)?, schedule, body, columns, rest))
    })?;
    rows.map(|row| {
        let (pool, schedule, body, columns, (reminder, skipped, confirmed)) = row?;
        let plan = columns.map(
            |(provider, breaks, days, request_minute, active_minutes, reserve)| {
                let days = decode::<Vec<String>>(days)?;
                Ok::<_, Error>(Plan {
                    provider: decode(provider)?,
                    breaks: decode(breaks)?,
                    days_off: days.iter().map(|day| date(day)).collect::<Result<_>>()?,
                    request_minute,
                    active_minutes,
                    reserve,
                    reminder: reminder == Some(true),
                })
            },
        );
        Ok(Saved {
            pool: links::decode_pool(pool)?,
            schedule,
            // A message of an older version may be one that is refused today.
            message: body.and_then(|body| body.try_into().ok()),
            plan: plan.transpose()?,
            skipped: skipped.map(|day| date(&day)).transpose()?,
            confirmed,
        })
    })
    .collect()
}

impl Store {
    pub fn plans(&self) -> Result<Vec<Saved>> {
        check_version(&self.0)?;
        read(&self.0, None)
    }

    /// Replaces what is saved, if that still has the revision `base`. Zero is
    /// for a new schedule. The revision in `schedule` is not read. Automatic
    /// sending stays on only when nothing but the reminder is different.
    pub fn save_plan(
        &mut self,
        pool: PoolId,
        base: u32,
        schedule: &Schedule,
        message: &Message,
        plan: &Plan,
    ) -> Result<u32> {
        let tx = self.write()?;
        let id = key(pool);
        let old = read(&tx, Some(&id))?.pop();
        if old.as_ref().map_or(0, |old| old.schedule.revision) != base {
            return Err(Error::Outdated);
        }
        let revision = next(base)?;
        tx.execute(
            "INSERT INTO schedules VALUES(?,?,?,?,?,?) ON CONFLICT(pool) DO UPDATE SET
             revision=excluded.revision,zone=excluded.zone,weekdays=excluded.weekdays,
             start_minute=excluded.start_minute,end_minute=excluded.end_minute",
            params![
                id,
                revision,
                schedule.zone,
                schedule.weekdays,
                schedule.start_minute,
                schedule.end_minute
            ],
        )?;
        tx.execute(
            "INSERT INTO messages VALUES(?,?) ON CONFLICT(pool) DO UPDATE SET body=excluded.body",
            params![id, message.as_str()],
        )?;
        let days: Vec<_> = plan.days_off.iter().map(Date::to_string).collect();
        tx.execute(
            "INSERT INTO plans(pool,provider,breaks,days_off,request_minute,active_minutes,
             reserve,reminder) VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(pool) DO UPDATE SET
             provider=excluded.provider,breaks=excluded.breaks,days_off=excluded.days_off,
             request_minute=excluded.request_minute,active_minutes=excluded.active_minutes,
             reserve=excluded.reserve,reminder=excluded.reminder",
            params![
                id,
                encode(&plan.provider)?,
                encode(&plan.breaks)?,
                encode(&days)?,
                plan.request_minute,
                plan.active_minutes,
                plan.reserve,
                plan.reminder
            ],
        )?;
        let same = old.is_some_and(|old| {
            let reminder = |old: Plan| Plan {
                reminder: plan.reminder,
                ..old
            };
            old.schedule
                == Schedule {
                    revision: base,
                    ..schedule.clone()
                }
                && old.message.as_ref() == Some(message)
                && old.plan.map(reminder).as_ref() == Some(plan)
        });
        if same {
            carry(&tx, &id, base, revision)?;
        }
        tx.commit()?;
        Ok(revision)
    }

    /// Switches automatic sending on for exactly the revision that the user
    /// saw. The caller checks first that it is possible.
    pub fn confirm_plan(&mut self, pool: PoolId, base: u32) -> Result<u32> {
        let tx = self.write()?;
        let id = key(pool);
        let revision = revise(&tx, &id, base)?;
        let sql = "UPDATE plans SET confirmed=? WHERE pool=?";
        if tx.execute(sql, params![revision, id])? != 1 {
            return Err(Error::Blocked);
        }
        tx.commit()?;
        Ok(revision)
    }

    /// Switches automatic sending off for one pool, or for all.
    pub fn disable_plans(&mut self, pool: Option<PoolId>) -> Result<()> {
        let tx = self.write()?;
        let pool = pool.map(key);
        // The new revision also stops a start that is already being checked.
        tx.execute(
            "UPDATE schedules SET revision=revision+1 WHERE (?1 IS NULL OR pool=?1) AND pool IN
             (SELECT pool FROM plans WHERE confirmed=schedules.revision)",
            [&pool],
        )?;
        let sql = "UPDATE plans SET confirmed=NULL WHERE ?1 IS NULL OR pool=?1";
        tx.execute(sql, [&pool])?;
        tx.commit()?;
        Ok(())
    }

    /// Skips the request of one workday, or takes that back.
    pub fn skip_request(&mut self, pool: PoolId, base: u32, day: Option<Date>) -> Result<u32> {
        let tx = self.write()?;
        let id = key(pool);
        let revision = revise(&tx, &id, base)?;
        let day = day.map(|day| day.to_string());
        let sql = "UPDATE plans SET skipped=? WHERE pool=?";
        if tx.execute(sql, params![day, id])? != 1 {
            return Err(Error::Blocked);
        }
        carry(&tx, &id, base, revision)?;
        tx.commit()?;
        Ok(revision)
    }
}
