//! Which subscription a snapshot belongs to. Names, plans and addresses never
//! prove it, only what the provider identified or the user linked.
use crate::Held;
use mms_domain::{AllowanceId, Field, Identity, PoolId, Snapshot};

/// The snapshot with the user's links, and the allowances that still belong to
/// nobody. Any of `known` could be the same one.
pub(crate) fn resolve(
    raw: &Snapshot,
    links: &[(AllowanceId, PoolId)],
    known: &[PoolId],
) -> (Snapshot, Vec<Held>) {
    let mut shown = raw.clone();
    let Field::Known(pools) = &mut shown.pools else {
        return (shown, Vec::new());
    };
    // A link must not name the account of a pool that has its own identity.
    let nameless = pools.iter().all(|p| p.identity != Identity::Verified);
    let mut used: Vec<AllowanceId> = pools
        .iter()
        .filter(|pool| pool.identity == Identity::Verified)
        .map(|pool| pool.allowance)
        .collect();
    for pool in pools.iter_mut() {
        let link = links.iter().find(|(from, _)| *from == pool.allowance);
        let Some((_, to)) = link.filter(|_| pool.identity == Identity::Unresolved) else {
            continue;
        };
        let fits = match shown.account {
            Field::Known(account) => account == to.account,
            Field::Missing(_) => nameless,
        };
        if fits && !used.contains(&to.allowance) {
            shown.account = Field::Known(to.account);
            (pool.allowance, pool.identity) = (to.allowance, Identity::UserLinked);
            used.push(to.allowance);
        }
    }
    let allowances: Vec<_> = pools.iter().map(|pool| pool.allowance).collect();
    let confirmed: Vec<_> = (0..allowances.len())
        .map(|index| shown.confirmed_pool(index))
        .collect();
    let held = allowances
        .into_iter()
        .zip(&confirmed)
        .filter(|(_, pool)| pool.is_none())
        .map(|(allowance, _)| Held {
            allowance,
            possible_duplicates: known
                .iter()
                .filter(|pool| !confirmed.contains(&Some(**pool)))
                .copied()
                .collect(),
        })
        .collect();
    (shown, held)
}

/// False as soon as anything shows another subscription. A new snapshot may
/// leave out what the last one had. Equal names prove nothing, but without an
/// account a different name or plan is enough to drop the old data.
pub(crate) fn same_subscription(last: &Snapshot, new: &Snapshot) -> bool {
    let same_account = match (&last.account, &new.account) {
        (Field::Known(last), Field::Known(new)) => last == new,
        (_, Field::Known(_)) => false,
        (_, Field::Missing(_)) => {
            !differs(&last.label, &new.label) && !differs(&last.plan, &new.plan)
        }
    };
    let same_pools = match (&last.pools, &new.pools) {
        (Field::Known(last), Field::Known(new)) => last
            .iter()
            .any(|last| new.iter().any(|new| new.allowance == last.allowance)),
        _ => true,
    };
    last.installation.id == new.installation.id
        && last.auth == new.auth
        && same_account
        && same_pools
}

fn differs(last: &Field<String>, new: &Field<String>) -> bool {
    matches!((last, new), (Field::Known(last), Field::Known(new)) if last != new)
}
