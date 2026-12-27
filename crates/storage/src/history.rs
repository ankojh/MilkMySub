//! The readings that a schedule preview can use. Cleanup may still have
//! expired rows to remove, so apply the retention limit here too.
use super::*;
use mms_domain::{Period, Pool};

pub(super) fn context(snapshot: &Snapshot, pool: &Pool) -> Result<Option<String>> {
    match &snapshot.plan {
        Field::Known(plan) if !plan.trim().is_empty() => encode(&(plan, pool.identity)).map(Some),
        _ => Ok(None),
    }
}

#[derive(Default)]
pub struct History {
    pub samples: Vec<Meter>,
    pub dispatches: Vec<UtcInstant>,
}

impl Store {
    pub fn learning_history(
        &self,
        snapshot: &Snapshot,
        pool: PoolId,
        now: UtcInstant,
    ) -> Result<History> {
        check_version(&self.0)?;
        let days = self.preferences()?.retention_days;
        let mut history = History::default();
        let Field::Known(pools) = &snapshot.pools else {
            return Ok(history);
        };
        let Some((_, shown)) = pools
            .iter()
            .enumerate()
            .find(|(i, _)| snapshot.confirmed_pool(*i) == Some(pool))
        else {
            return Ok(history);
        };
        let Some(context) = context(snapshot, shown)? else {
            return Ok(history);
        };
        if days == 0
            || !matches!(snapshot.observed_at, Field::Known(at) if at.value() <= now.value())
        {
            return Ok(history);
        }
        let pool = key(pool);
        let from = timestamp(
            now.value()
                .saturating_sub(time::Duration::days(days.into())),
        );
        let until = timestamp(now.value());
        let mut query = self.0.prepare(
            "SELECT o.context,o.meter FROM observations o JOIN installations i ON i.id=o.installation
             WHERE o.pool=? AND i.id=? AND i.provider=? AND o.observed_at BETWEEN ? AND ?
             AND json_extract(o.meter,'$.period.known')=json_extract(?,'$')
             ORDER BY o.observed_at DESC,o.id DESC",
        )?;
        let mut rows = query.query(params![
            pool,
            snapshot.installation.id.0.to_string(),
            encode(&snapshot.installation.provider)?,
            from,
            until,
            encode(&Period::Short)?
        ])?;
        while let Some(row) = rows.next()? {
            // A switch back to an earlier plan starts a new history too.
            if row.get::<_, Option<String>>(0)?.as_ref() != Some(&context) {
                break;
            }
            history.samples.push(decode(row.get(1)?)?);
        }
        history.samples.reverse();

        // All kinds, including auxiliary work and sends of unknown outcome.
        // A reservation alone did not use the allowance.
        history.dispatches = self
            .0
            .prepare(
                "SELECT json_quote(t.at) FROM attempts a JOIN transitions t ON t.attempt=a.id
             WHERE a.pool=? AND t.state='dispatching' AND t.at BETWEEN ? AND ?",
            )?
            .query_map(params![pool, from, until], |row| row.get(0))?
            .map(|at| decode(at?))
            .collect::<Result<_>>()?;
        Ok(history)
    }
}
