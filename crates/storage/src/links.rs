//! What the user linked, and which pools a provider has shown before.
use super::*;
use mms_domain::{AccountId, AccountRef, AllowanceId, InstallationId, WorkspaceId};

pub(super) const POOL: &str =
    "json_quote(p.account),json_quote(p.workspace),json_quote(p.allowance)";

/// Reads the columns of [`POOL`], which start at `first`.
pub(super) fn pool(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<[String; 3]> {
    Ok([row.get(first)?, row.get(first + 1)?, row.get(first + 2)?])
}
pub(super) fn decode_pool([account, workspace, allowance]: [String; 3]) -> Result<PoolId> {
    Ok(PoolId {
        account: AccountRef {
            billing_account: decode::<AccountId>(account)?,
            workspace: decode::<WorkspaceId>(workspace)?,
        },
        allowance: decode(allowance)?,
    })
}

/// A CLI, and the label and plan of its account.
pub type PoolUse = (ProviderId, Field<String>, Field<String>);

impl Store {
    /// Every confirmed pool that an installation of this provider has shown.
    pub fn known_pools(&self, provider: ProviderId) -> Result<Vec<PoolId>> {
        check_version(&self.0)?;
        let mut query = self.0.prepare(&format!(
            "SELECT DISTINCT {POOL} FROM pools p JOIN sightings s ON s.pool=p.id
             JOIN installations i ON i.id=s.installation WHERE i.provider=? ORDER BY p.id"
        ))?;
        query
            .query_map([encode(&provider)?], |row| pool(row, 0))?
            .map(|row| decode_pool(row?))
            .collect()
    }

    /// Every CLI that has shown this pool, with the label and plan of its
    /// account when it was last read.
    pub fn uses(&self, pool: PoolId) -> Result<Vec<PoolUse>> {
        check_version(&self.0)?;
        let mut query = self.0.prepare(
            "SELECT DISTINCT i.provider,a.label,a.plan FROM sightings s
             JOIN installations i ON i.id=s.installation JOIN pools p ON p.id=s.pool
             JOIN accounts a ON a.account=p.account AND a.workspace=p.workspace
             WHERE p.id=? ORDER BY i.provider",
        )?;
        query
            .query_map([key(pool)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .map(|row| {
                let (provider, label, plan) = row?;
                Ok((decode(provider)?, decode(label)?, decode(plan)?))
            })
            .collect()
    }

    pub fn links(&self, installation: InstallationId) -> Result<Vec<(AllowanceId, PoolId)>> {
        check_version(&self.0)?;
        let mut query = self.0.prepare(&format!(
            "SELECT json_quote(l.allowance),{POOL} FROM links l JOIN pools p ON p.id=l.pool
             WHERE l.installation=?"
        ))?;
        query
            .query_map([installation.0.to_string()], |row| {
                Ok((row.get(0)?, pool(row, 1)?))
            })?
            .map(|row| {
                let (allowance, pool) = row?;
                Ok((decode(allowance)?, decode_pool(pool)?))
            })
            .collect()
    }

    /// Saves the user's link together with the snapshot it gives. The pool
    /// loses its schedule, message and approved tasks, because they were agreed
    /// to for another link. Samples of an earlier pool stay with that pool.
    pub fn link(&mut self, allowance: AllowanceId, to: PoolId, linked: &Snapshot) -> Result<()> {
        let tx = self.write()?;
        record(&tx, linked)?;
        tx.execute(
            "INSERT INTO links VALUES(?,?,?) ON CONFLICT(installation,allowance)
             DO UPDATE SET pool=excluded.pool",
            params![
                linked.installation.id.0.to_string(),
                allowance.0.to_string(),
                key(to)
            ],
        )?;
        tx.execute("DELETE FROM messages WHERE pool=?", [key(to)])?;
        tx.execute("DELETE FROM schedules WHERE pool=?", [key(to)])?;
        let queued = "UPDATE queue_tasks SET approved=NULL WHERE pool=?";
        tx.execute(queued, [key(to)])?;
        tx.commit()?;
        Ok(())
    }

    pub fn unlink(&mut self, installation: InstallationId, allowance: AllowanceId) -> Result<()> {
        let tx = self.write()?;
        tx.execute(
            "DELETE FROM links WHERE installation=? AND allowance=?",
            [installation.0.to_string(), allowance.0.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }
}
