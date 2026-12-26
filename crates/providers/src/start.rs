//! What every start shares: one run of the CLI with the user's message, and
//! what its end says about whether the message went out.
use crate::{
    check::unanswered,
    launch::Executable,
    process::{Call, Operation, Outcome as Ended, Output, run},
};
use mms_domain::adapter::{AdapterError, Outcome, Receipt, Request, WallClock};
use std::{ffi::OsString, time::Duration};

/// Run the CLI once, with the message on stdin. An error means that it never
/// ran. Once it ran, only an answer that `accepted` recognizes is clear.
/// Everything else may have been sent, so nothing here tries again.
pub(crate) fn send(
    executable: &Executable,
    args: &[OsString],
    request: &Request<'_>,
    clock: &dyn WallClock,
    cancelled: &dyn Fn() -> bool,
    accepted: fn(&Output) -> bool,
) -> Outcome<Receipt> {
    let call = Call {
        operation: Operation::Start,
        args,
        input: request.message.as_bytes(),
        timeout: Duration::from_millis(request.timeout_ms.get().into()),
        max_output: request.max_output_bytes.get() as usize,
    };
    // Last, because the checks before a start take time.
    if clock.now().value() >= request.until.value() {
        return Err(AdapterError::Timeout);
    }
    match run(executable, &call, cancelled).0 {
        Ok(output) if accepted(&output) => Ok(Receipt::Accepted { reset_at: None }),
        Ok(_) => Ok(Receipt::Uncertain),
        Err(error) if error.started => Ok(Receipt::Uncertain),
        Err(error) if error.outcome == Ended::NotCleared => Err(AdapterError::Unsupported),
        Err(error) => Err(unanswered(error.outcome)),
    }
}

/// Fixtures can stand in for missing provider evidence only on a tested CLI.
pub(crate) fn evidence(
    provider: mms_domain::ProviderId,
    version: Option<&str>,
    fixture: bool,
) -> mms_domain::StartEvidence {
    use mms_domain::StartEvidence::*;
    match crate::compatibility::start_evidence(provider, version) {
        Incomplete if cfg!(debug_assertions) && fixture => Verified,
        result => result,
    }
}
