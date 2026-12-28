//! What the audited CLI versions support. Sources: `docs/providers`.
use mms_domain::{ProviderId, Rule, StartEvidence};
use serde::{Deserialize, Serialize};

/// Official installation documentation addresses.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallPage {
    Codex,
    ClaudeCode,
    OpenCode,
    Node,
}

impl InstallPage {
    pub const fn address(self) -> &'static str {
        match self {
            Self::Codex => "https://learn.chatgpt.com/docs/codex/cli",
            Self::ClaudeCode => "https://code.claude.com/docs/en/setup",
            Self::OpenCode => "https://opencode.ai/docs/",
            Self::Node => "https://nodejs.org/en/download",
        }
    }
}

impl From<ProviderId> for InstallPage {
    fn from(provider: ProviderId) -> Self {
        match provider {
            ProviderId::Codex => Self::Codex,
            ProviderId::ClaudeCode => Self::ClaudeCode,
            ProviderId::OpenCode => Self::OpenCode,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    /// Reproduced with the tested version.
    Verified,
    /// Stated by the provider or its schema. Not yet seen with a real account.
    Documented,
    /// Works with the tested version. Try it here too, and show only answers
    /// that validate, with the reason beside them.
    Untested,
    Unknown,
    /// The CLI has no such operation.
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Support {
    pub evidence: Evidence,
    /// Shown to the user.
    pub reason: &'static str,
    /// What the user can do by hand.
    pub instead: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Compatibility {
    pub tested_version: &'static str,
    pub discover: Support,
    /// Sign-in and plan.
    pub inspect: Support,
    /// Usage limits and reset times.
    pub refresh: Support,
    /// What the CLI can prove, not whether the provider permits it. That is
    /// [`Permission`](mms_domain::Permission).
    pub automatic_start: Support,
}

impl Support {
    /// For reading only. Starts need [`start_evidence`].
    pub fn may_read(&self) -> bool {
        matches!(
            self.evidence,
            Evidence::Verified | Evidence::Documented | Evidence::Untested
        )
    }
}

const fn support(evidence: Evidence, reason: &'static str, instead: &'static str) -> Support {
    Support {
        evidence,
        reason,
        instead,
    }
}

const DISCOVER: Support = support(
    Evidence::Verified,
    "The app finds the CLI and reads its version.",
    "Choose the CLI's path yourself if it is not found.",
);

const CODEX: Compatibility = Compatibility {
    tested_version: "0.180.0",
    discover: DISCOVER,
    inspect: support(
        Evidence::Documented,
        "Codex reports the sign-in type and plan.",
        "Run `codex login status`.",
    ),
    refresh: support(
        Evidence::Documented,
        "Codex reports usage limits and reset times for ChatGPT sign-ins.",
        "Open Settings > Usage in ChatGPT.",
    ),
    automatic_start: support(
        Evidence::Unknown,
        "Codex does not report whether a usage period is running, or whether it can go on to paid credits.",
        "Set a reminder and send the first message yourself.",
    ),
};

const CLAUDE_CODE: Compatibility = Compatibility {
    tested_version: "2.1.358",
    discover: DISCOVER,
    inspect: support(
        Evidence::Documented,
        "Claude Code reports whether you are signed in and how.",
        "Run `claude auth status`.",
    ),
    refresh: support(
        Evidence::Verified,
        "Claude Code reports five-hour and weekly usage limits for Claude subscriptions.",
        "Update Claude Code, or open Settings > Usage in Claude.",
    ),
    automatic_start: support(
        Evidence::Unavailable,
        "Claude Code does not report whether a usage period is running, or whether paid usage is on.",
        "Set a reminder and send the first message yourself.",
    ),
};

const OPEN_CODE: Compatibility = Compatibility {
    tested_version: "1.19.6",
    discover: DISCOVER,
    inspect: support(
        Evidence::Verified,
        "OpenCode lists the providers set up in it. It does not report whether a Go subscription is active, or which plan it is.",
        "Run `opencode auth list`.",
    ),
    refresh: support(
        Evidence::Unavailable,
        "Go limits are available only from OpenCode's web service with your key, which this app does not read.",
        "Open the Go page in the OpenCode console.",
    ),
    automatic_start: support(
        Evidence::Unavailable,
        "OpenCode does not report whether Go is active, how much is left, or whether your paid balance is used after a limit.",
        "Set a reminder and send the first message yourself.",
    ),
};

/// A version that was not audited can still be read, but never started.
pub fn compatibility(provider: ProviderId, version: Option<&str>) -> Compatibility {
    let tested = match provider {
        ProviderId::Codex => CODEX,
        ProviderId::ClaudeCode => CLAUDE_CODE,
        ProviderId::OpenCode => OPEN_CODE,
    };
    if version == Some(tested.tested_version) {
        return tested;
    }
    let read = |known: Support| {
        if !known.may_read() {
            return known;
        }
        Support {
            evidence: Evidence::Untested,
            reason: "Not tested with this version. The app shows only what it can check.",
            ..known
        }
    };
    Compatibility {
        inspect: read(tested.inspect),
        refresh: read(tested.refresh),
        automatic_start: Support {
            evidence: Evidence::Unknown,
            reason: "Automatic starts have not been checked with this CLI version.",
            ..tested.automatic_start
        },
        ..tested
    }
}

/// The technical half of a start. Necessary, never sufficient: it also needs
/// permission, and the account and its limits are checked each time.
pub fn start_evidence(provider: ProviderId, version: Option<&str>) -> StartEvidence {
    let report = compatibility(provider, version);
    if version != Some(report.tested_version) {
        StartEvidence::UntestedVersion
    } else if report.automatic_start.evidence == Evidence::Verified {
        StartEvidence::Verified
    } else {
        StartEvidence::Incomplete
    }
}

/// Scheduled starts use only the local CLI versions checked for isolation.
/// Keep the stricter evidence for other operations, including queued tasks.
pub fn scheduled_evidence(provider: ProviderId, version: Option<&str>) -> StartEvidence {
    match start_evidence(provider, version) {
        StartEvidence::Incomplete
            if mms_domain::Permission::scheduled(provider).allows(provider) =>
        {
            StartEvidence::Scheduled
        }
        evidence => evidence,
    }
}

/// Whether documented options of the CLI limit what one queued task can use of a
/// subscription. The app's own time limit does not count: it ends the CLI, and
/// what the provider has already done stays used. Sources and what is missing
/// for each one: `docs/providers/README.md#queued-tasks`.
pub const fn job_bound(provider: ProviderId) -> bool {
    match provider {
        // The only token limit is under development and off (X9).
        ProviderId::Codex => false,
        // The budget is an estimate in dollars, and one answer can pass it (C7).
        ProviderId::ClaudeCode => false,
        // No option of `run` limits what it can use (O8).
        ProviderId::OpenCode => false,
    }
}

/// How a Codex period starts, where OpenAI documents it: the five-hour one on
/// Plus. Source: `docs/providers/codex.md`.
pub(crate) fn codex_rule(
    version: Option<&str>,
    plan: Option<&str>,
    limit: &str,
    seconds: u32,
) -> Rule {
    let documented = version == Some(CODEX.tested_version)
        && plan == Some("plus")
        && limit == "codex"
        && seconds == 5 * 60 * 60;
    if documented {
        Rule::FirstUse
    } else {
        Rule::Unknown
    }
}

/// Claude's five-hour period starts with the first message. For the weekly one
/// this is not documented. Source: `docs/providers/README.md`.
pub(crate) fn claude_rule(version: Option<&str>, seconds: u32) -> Rule {
    if version == Some(CLAUDE_CODE.tested_version) && seconds == 5 * 60 * 60 {
        Rule::FirstUse
    } else {
        Rule::Unknown
    }
}
