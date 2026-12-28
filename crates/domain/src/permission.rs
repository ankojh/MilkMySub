//! The lock on automatic sending.
use crate::ProviderId;

#[cfg(all(feature = "fake-permission", not(debug_assertions)))]
compile_error!("`fake-permission` is for tests and must never be in a release build");

/// Which local CLI operation the host permits. It says nothing about what the CLI can prove, which
/// is [`StartEvidence`](crate::StartEvidence). A start needs both.
///
/// It is never read from a setting, a file, the environment or the database,
/// so there is no way to create one from data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Permission {
    provider: ProviderId,
    cleared: bool,
}

impl Permission {
    /// For the local scheduler only. The user must separately enable the exact
    /// revision and first request. Never grants permission for queued tasks.
    pub const fn scheduled(provider: ProviderId) -> Self {
        Self {
            provider,
            cleared: matches!(provider, ProviderId::Codex | ProviderId::ClaudeCode),
        }
    }

    /// The reviewed answer for each provider. Changing one needs a written
    /// confirmation from legal, a code review and a release.
    pub const fn of(provider: ProviderId) -> Self {
        let cleared = match provider {
            ProviderId::Codex => false,
            ProviderId::ClaudeCode => false,
            ProviderId::OpenCode => false,
        };
        Self { provider, cleared }
    }

    /// For tests with a fake CLI. No release build can contain it.
    #[cfg(feature = "fake-permission")]
    pub const fn fake(provider: ProviderId) -> Self {
        Self {
            provider,
            cleared: true,
        }
    }

    /// A permission for one provider never counts for another.
    pub fn allows(self, provider: ProviderId) -> bool {
        self.cleared && self.provider == provider
    }
}

/// Whether a provider allows this app to run queued tasks, and whether that was
/// reviewed. A task sends the user's data and not a short message, so a cleared
/// start never clears a task. A task needs this and [`Permission`].
///
/// Like [`Permission`], it is never read from data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JobPermission(Permission);

impl JobPermission {
    /// The reviewed answer for each provider. Changing one needs the same as
    /// [`Permission::of`], and a documented limit for what one task can use.
    pub const fn of(provider: ProviderId) -> Self {
        let cleared = match provider {
            ProviderId::Codex => false,
            ProviderId::ClaudeCode => false,
            ProviderId::OpenCode => false,
        };
        Self(Permission { provider, cleared })
    }

    /// For tests with a fake CLI. No release build can contain it.
    #[cfg(feature = "fake-permission")]
    pub const fn fake(provider: ProviderId) -> Self {
        Self(Permission::fake(provider))
    }

    pub fn allows(self, provider: ProviderId) -> bool {
        self.0.allows(provider)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ProviderId::*;

    /// If this fails, automatic sending was unlocked. See [`Permission::of`].
    #[test]
    fn no_provider_is_cleared() {
        for provider in [Codex, ClaudeCode, OpenCode] {
            for other in [Codex, ClaudeCode, OpenCode] {
                assert!(!Permission::of(provider).allows(other));
                assert!(!JobPermission::of(provider).allows(other));
            }
        }
    }
}
