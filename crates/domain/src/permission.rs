//! The lock on automatic sending.
use crate::ProviderId;

#[cfg(all(feature = "fake-permission", not(debug_assertions)))]
compile_error!("`fake-permission` is for tests and must never be in a release build");

/// Whether a provider allows this app to send on a schedule, as confirmed by
/// the owner's legal team. It says nothing about what the CLI can prove, which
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
            }
        }
    }
}
