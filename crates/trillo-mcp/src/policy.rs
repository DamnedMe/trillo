//! What the user lets agents do (Impostazioni > Agenti), saved with the
//! other settings of this computer.

use serde::{Deserialize, Serialize};

/// The port the server listens on unless the user picks another.
pub const DEFAULT_PORT: u16 = 47615;

/// Which chats agents see.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    /// None: the server answers, but every chat looks like it does not exist.
    #[default]
    Nessuna,
    /// Only the chats in [`Policy::chosen`].
    Scelte,
    Tutte,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    /// The server runs (off until the user turns it on).
    pub enabled: bool,
    pub port: u16,
    /// The secret an agent sends with every request (`Authorization:
    /// Bearer …`); empty until the server first starts.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub token: String,
    pub chats: Access,
    /// The chats picked one by one, by id.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chosen: Vec<String>,
    /// Agents may write (messages, reactions, polls, votes, trilli).
    pub write: bool,
    /// Every write waits for the user's OK in the window (on unless turned
    /// off). The user may still let one agent write alone in one chat for
    /// a while, when it asks.
    pub review: bool,
    /// Agents read the calendar (events, who is busy when).
    pub calendar: bool,
    /// Agents may plan events and answer invitations (through review too).
    pub meetings: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
            token: String::new(),
            chats: Access::Nessuna,
            chosen: vec![],
            write: false,
            review: true,
            calendar: false,
            meetings: false,
        }
    }
}

impl Policy {
    /// Whether agents may read `chat`.
    pub fn can_read(&self, chat: &str) -> bool {
        self.enabled
            && match self.chats {
                Access::Nessuna => false,
                Access::Scelte => self.chosen.iter().any(|c| c == chat),
                Access::Tutte => true,
            }
    }

    /// Whether agents may write in `chat` (with or without review).
    pub fn can_write(&self, chat: &str) -> bool {
        self.write && self.can_read(chat)
    }

    pub fn can_see_calendar(&self) -> bool {
        self.enabled && (self.calendar || self.meetings)
    }

    pub fn can_plan(&self) -> bool {
        self.enabled && self.meetings
    }
}

/// A new secret for agents: 32 random bytes in hex.
pub fn new_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the system gives random bytes");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(chats: Access, chosen: &[&str], write: bool) -> Policy {
        Policy {
            enabled: true,
            chats,
            chosen: chosen.iter().map(|c| c.to_string()).collect(),
            write,
            ..Policy::default()
        }
    }

    #[test]
    fn chats_are_seen_only_as_allowed() {
        assert!(!on(Access::Nessuna, &[], true).can_read("a"));
        assert!(on(Access::Tutte, &[], false).can_read("a"));
        assert!(!on(Access::Tutte, &[], false).can_write("a"));
        let some = on(Access::Scelte, &["a"], true);
        assert!(some.can_read("a") && some.can_write("a"));
        assert!(!some.can_read("b") && !some.can_write("b"));
        let mut off = on(Access::Tutte, &[], true);
        off.enabled = false;
        assert!(!off.can_read("a") && !off.can_write("a") && !off.can_see_calendar());
    }

    #[test]
    fn saved_as_toml_and_read_back_with_defaults() {
        let p = on(Access::Scelte, &["x", "y"], true);
        let text = toml::to_string(&p).unwrap();
        assert_eq!(toml::from_str::<Policy>(&text).unwrap(), p);
        let old: Policy = toml::from_str("enabled = true").unwrap();
        assert!(old.review && old.port == DEFAULT_PORT && old.chats == Access::Nessuna);
    }

    #[test]
    fn tokens_are_long_and_different() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }
}
