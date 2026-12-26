//! What the audited CLI versions support. Sources: `docs/providers`.
use mms_domain::ProviderId;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    /// Reproduced with the tested version.
    Verified,
    /// Stated by the provider or its schema. Not yet seen with a real account.
    Documented,
    Unknown,
    /// The CLI has no such operation.
    Unavailable,
    /// The provider's terms or documentation rule it out.
    NotPermitted,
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
    pub automatic_start: Support,
}

impl Compatibility {
    /// Necessary, never sufficient: the account and its limits need checks too.
    pub fn may_start(&self) -> bool {
        self.automatic_start.evidence == Evidence::Verified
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
        "OpenAI does not say whether another app may start a usage period on a schedule, and Codex does not report whether a period has started.",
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
        Evidence::Unavailable,
        "Claude Code has no command that reads usage limits. It only passes them to a status line during a session.",
        "Set up the status line, or open Settings > Usage in Claude.",
    ),
    automatic_start: support(
        Evidence::NotPermitted,
        "Anthropic does not permit other apps to send requests through a Claude subscription.",
        "Set a reminder and send the first message yourself.",
    ),
};

const OPEN_CODE: Compatibility = Compatibility {
    tested_version: "1.19.6",
    discover: DISCOVER,
    inspect: support(
        Evidence::Unavailable,
        "OpenCode lists configured providers. It does not report whether a Go subscription is active.",
        "Open the Go page in the OpenCode console.",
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

/// Everything beyond discovery is unknown for a version that was not audited.
pub fn compatibility(provider: ProviderId, version: Option<&str>) -> Compatibility {
    let tested = match provider {
        ProviderId::Codex => CODEX,
        ProviderId::ClaudeCode => CLAUDE_CODE,
        ProviderId::OpenCode => OPEN_CODE,
    };
    if version == Some(tested.tested_version) {
        return tested;
    }
    let unknown = |known: Support| Support {
        // A ban does not depend on the installed version.
        evidence: match known.evidence {
            Evidence::NotPermitted => Evidence::NotPermitted,
            _ => Evidence::Unknown,
        },
        reason: match known.evidence {
            Evidence::NotPermitted => known.reason,
            _ => "This CLI version has not been checked with the app.",
        },
        instead: known.instead,
    };
    Compatibility {
        inspect: unknown(tested.inspect),
        refresh: unknown(tested.refresh),
        automatic_start: unknown(tested.automatic_start),
        ..tested
    }
}
