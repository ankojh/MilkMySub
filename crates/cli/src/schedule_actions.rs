//! Switching off takes effect immediately, even if persistence needs a retry.
use mms_dispatch::Schedules;
use mms_domain::PoolId;

pub fn disable(schedules: &Schedules, pool: Option<PoolId>) -> Result<(), &'static str> {
    schedules.disable(pool);
    let after = schedules.view();
    if after.unsaved {
        Err(
            "Switching off couldn't be saved. Check free disk space and permissions, then try again.",
        )
    } else if !after.readable {
        Err("The saved schedules can't be read.")
    } else {
        Ok(())
    }
}
