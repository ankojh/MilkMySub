//! What every start and every queued task shares: one run of the CLI with the
//! user's text, and what its end says about whether the text went out.
use crate::{
    check::unanswered,
    launch::Executable,
    process::{Call, Operation, Outcome as Ended, Output, run},
};
use mms_domain::adapter::{AdapterError, JobAnswer, Outcome, Receipt, Request, WallClock};
use std::{ffi::OsString, time::Duration};

/// Run the CLI once, with the message on stdin. An error means that it never
/// ran. Once it ran, only an answer that `read` recognizes is clear. Everything
/// else may have been sent (`None`), so nothing here tries again.
pub(crate) fn send<T>(
    executable: &Executable,
    operation: Operation,
    args: &[OsString],
    request: &Request<'_>,
    clock: &dyn WallClock,
    cancelled: &dyn Fn() -> bool,
    read: fn(&Output) -> Option<T>,
) -> Outcome<Option<T>> {
    let call = Call {
        operation,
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
        Ok(output) => Ok(read(&output)),
        Err(error) if error.started => Ok(None),
        Err(error) if error.outcome == Ended::NotCleared => Err(AdapterError::Unsupported),
        Err(error) => Err(unanswered(error.outcome)),
    }
}

pub(crate) fn receipt(accepted: Option<()>) -> Receipt {
    accepted.map_or(Receipt::Uncertain, |()| Receipt::Accepted {
        reset_at: None,
    })
}

/// An empty answer is no clear end.
pub(crate) fn answer(text: Option<String>) -> JobAnswer {
    let text = text.filter(|text| !text.trim().is_empty());
    text.map_or(JobAnswer::Uncertain, JobAnswer::Text)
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
