//! The one line that a scheduled start sends.
use serde::{Deserialize, Serialize};

/// In Unicode code points, so an emoji can count as more than one.
pub const MAX_MESSAGE: usize = 120;

/// Trimmed, one line, 1 to [`MAX_MESSAGE`] characters. Its text never shows in
/// debug output.
#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Message(String);

#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
pub enum BadMessage {
    #[error("Enter a message.")]
    Empty,
    #[error("Use at most 120 characters. Some emoji count as more than one.")]
    TooLong,
    #[error("Use one line without tabs or other control characters.")]
    NotOneLine,
}

impl Message {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Message {
    type Error = BadMessage;
    fn try_from(text: String) -> Result<Self, BadMessage> {
        let text = text.trim();
        let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
        if text.is_empty() {
            Err(BadMessage::Empty)
        } else if text.contains(breaks) {
            Err(BadMessage::NotOneLine)
        } else if text.chars().count() > MAX_MESSAGE {
            Err(BadMessage::TooLong)
        } else {
            Ok(Self(text.to_owned()))
        }
    }
}

impl From<Message> for String {
    fn from(message: Message) -> Self {
        message.0
    }
}

impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Message(..)")
    }
}
