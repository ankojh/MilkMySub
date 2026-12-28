//! History deletion notices shared by the prompt and Settings.
pub const CLEAR_WARNING: &str = "This deletes all saved usage readings and reasons for blocked starts. This can't be undone.\n\
What stays: your schedules, settings, CLI sign-ins, recorded requests under Activity, claimed reminders, and queued tasks with their data and results.";

pub fn retention_delete_warning(current: u16, days: u16) -> String {
    if days == 0 {
        format!(
            "Changing history retention from {} to 0 days will delete saved usage readings and blocked-start reasons at once, and stop recording new ones.",
            format_days(current)
        )
    } else {
        format!(
            "Changing history retention from {} to {} will delete usage readings and blocked-start reasons older than {} at once.",
            format_days(current),
            format_days(days),
            format_days(days)
        )
    }
}

pub fn format_days(days: u16) -> String {
    if days == 1 {
        "1 day".to_owned()
    } else {
        format!("{days} days")
    }
}
