//! What the adapters share when they turn answers into contracts.
use mms_domain::ProviderId;
use serde_json::Value;
use uuid::Uuid;

/// Short printable text, or nothing.
pub(crate) fn text(value: &Value) -> Option<String> {
    plain(value.as_str()?)
}

pub(crate) fn plain(text: &str) -> Option<String> {
    let text = text.trim();
    let plain = !text.is_empty() && text.len() <= 200 && !text.chars().any(char::is_control);
    plain.then(|| text.to_owned())
}

/// The same input always gives the same ID, so nothing needs to be saved to
/// recognize an account again, and provider identifiers never leave here.
pub(crate) fn local_id(provider: ProviderId, parts: &[&str]) -> Uuid {
    const SPACE: Uuid = Uuid::from_u128(0x5d0c_1f7e_93b4_4a52_8f6e_2b7a_c41d_9e30);
    let mut name = match provider {
        ProviderId::Codex => "codex",
        ProviderId::ClaudeCode => "claude-code",
        ProviderId::OpenCode => "opencode",
    }
    .to_owned();
    for part in parts {
        name.push('\0');
        name.push_str(part);
    }
    Uuid::new_v5(&SPACE, name.as_bytes())
}

/// Names the program itself, whatever link leads to it.
pub(crate) fn installation_id(provider: ProviderId, resolved: &std::path::Path) -> Uuid {
    local_id(provider, &["installation", &resolved.to_string_lossy()])
}
