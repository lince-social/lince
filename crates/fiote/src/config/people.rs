//! What the redesigned Fiote Castle asks of its host: this computer's provider accounts, the
//! sidebar's threads with who is in them and what they are doing, and the choices a thread keeps.
//!
//! These are plain data. The Cell fills them in `crates/cell/src/fiote`; the Castle reads them as
//! the JSON of [`super::Status`].

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::communication::connection::Support;

/// What an account can do now, in the words the Providers page shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AccountState {
    /// A local service or agent program was found but has not been used.
    Found,
    /// A browser sign-in is waiting to finish.
    Pending,
    /// Signed in, a key is saved, or no key is needed.
    #[default]
    Ready,
    /// The sign-in expired or was refused.
    SignInAgain,
    /// Signed in, but the plan does not allow inference.
    PlanUnavailable,
    /// The last check could not reach the service.
    Unreachable,
    /// A real test message was answered.
    Answered,
}

/// One model an account offers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelChoice {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub reasoning: Vec<String>,
    #[serde(default)]
    pub fast: bool,
    #[serde(default)]
    pub context_bytes: Option<usize>,
    /// Whether the model can use the workspace. Unknown until a source says otherwise.
    #[serde(default)]
    pub tools: Support,
}

/// A provider account on this computer, joined across every Fiote that saved it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Account {
    /// Stable for one provider, sign-in method, endpoint and account.
    pub id: String,
    /// "model", "harness" or "external".
    pub route: String,
    pub provider: String,
    pub provider_label: String,
    pub auth_method: String,
    pub auth_label: String,
    pub endpoint: String,
    /// A safe hint of the account, never a secret.
    pub hint: String,
    pub state: AccountState,
    /// When it was last checked, RFC 3339.
    #[serde(default)]
    pub checked_at: Option<String>,
    /// What the last check said, in words.
    #[serde(default)]
    pub detail: String,
    /// The Fiote Records using it.
    #[serde(default)]
    pub used_by: Vec<String>,
    /// The account's models, when its catalog was read.
    #[serde(default)]
    pub models: Vec<ModelChoice>,
    /// Starred models, by id.
    #[serde(default)]
    pub favorites: Vec<String>,
    /// The model new Fiotes start with on this account.
    #[serde(default)]
    pub default_model: Option<String>,
}

/// Whether a participant is a person or a Fiote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ParticipantKind {
    #[default]
    Person,
    Fiote,
}

/// What a participant is doing in one thread, most urgent first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Activity {
    /// Mentioned you since you last read.
    Mentioned,
    /// Asked you a question or for permission.
    Asked,
    /// A reply you started failed.
    Failed,
    /// A Fiote writes a reply or runs a step.
    Working,
    /// A person types in the thread's message field.
    Writing,
    /// A message waits for a busy Fiote or for a free run.
    Waiting,
    /// Someone pressed Stop or the run was interrupted.
    Stopped,
    #[default]
    Rest,
}

impl Activity {
    /// Whether this waits for the local person.
    pub fn needs_you(self) -> bool {
        matches!(self, Self::Mentioned | Self::Asked | Self::Failed)
    }

    /// Whether this moves on screen.
    pub fn moves(self) -> bool {
        matches!(self, Self::Working | Self::Writing)
    }
}

/// Someone in a thread: their face and what they are doing there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Participant {
    pub id: String,
    pub name: String,
    pub kind: ParticipantKind,
    /// The picture, as an absolute path to a local image file, when there is one the local
    /// person may see.
    #[serde(default)]
    pub picture: Option<String>,
    /// Two characters for a face without a picture. See [`face`].
    pub initials: String,
    /// Which of six theme tints the initials sit on.
    pub tint: u8,
    #[serde(default)]
    pub activity: Activity,
}

/// How a recipient takes the local person's messages in one thread.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecipientMode {
    #[default]
    Always,
    Mentioned,
}

/// A standing recipient of the local person's messages in one thread.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipient {
    /// A Fiote or Person Record, or "automatic".
    pub id: String,
    #[serde(default)]
    pub mode: RecipientMode,
}

/// The account, model, thinking and speed one Fiote uses in one thread.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadChoice {
    pub fiote: String,
    /// An [`Account::id`]. Empty uses the Fiote's own.
    #[serde(default)]
    pub account: String,
    /// Empty uses the Fiote's own.
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub fast: bool,
}

/// Which threads the sidebar asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadQuery {
    #[serde(default)]
    pub search: String,
    /// Only threads of this source Record.
    #[serde(default)]
    pub record: Option<String>,
    /// Only threads with this participant.
    #[serde(default)]
    pub participant: Option<String>,
    /// Only threads that are open work: something is running, waiting or needs you.
    #[serde(default)]
    pub open_work: bool,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub limit: usize,
}

/// One row of the sidebar.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadRow {
    pub thread: String,
    pub title: String,
    /// The Record the thread belongs to.
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub source_title: String,
    /// The task Record of assigned work, when there is one.
    #[serde(default)]
    pub task: Option<String>,
    /// RFC 3339.
    #[serde(default)]
    pub last_activity: String,
    #[serde(default)]
    pub pinned: bool,
    /// Something arrived since the local person last read it.
    #[serde(default)]
    pub unread: bool,
    /// Ordered for the face stack: whoever needs you, then whoever works or writes, then the
    /// latest author. The local person is left out unless alone.
    #[serde(default)]
    pub participants: Vec<Participant>,
    /// What is happening now, in words, or empty at rest.
    #[serde(default)]
    pub words: String,
    /// The last message, for the row's tooltip.
    #[serde(default)]
    pub preview: String,
    /// For a side thread, the thread it was delegated from: the sidebar shows it under that one.
    #[serde(default)]
    pub parent_thread: Option<String>,
    /// While Fiotes answer each other after the person's last message: the replies they used and
    /// the most they may use, as in "Design and Research are talking · 2 of 4".
    #[serde(default)]
    pub talk: Option<(u8, u8)>,
}

impl ThreadRow {
    /// The most urgent activity in the thread.
    pub fn activity(&self) -> Activity {
        self.participants
            .iter()
            .map(|p| p.activity)
            .min()
            .unwrap_or_default()
    }
}

/// The sidebar's threads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadList {
    pub rows: Vec<ThreadRow>,
    pub total: usize,
    /// The local person's participant id: the author of their own messages.
    #[serde(default)]
    pub me: Option<String>,
}

/// The two characters and tint of a face without a picture.
///
/// Two or more words give the first letters of the first two; one word gives its first two
/// letters. Letters of any script count; punctuation, digits and emoji do not. With fewer than
/// two letters, the first two characters of the uppercase hexadecimal SHA-256 of `id`. The tint
/// is one of six, chosen by the same hash, so the same id looks the same on every device.
pub fn face(id: &str, name: &str) -> (String, u8) {
    let hash = Sha256::digest(id.as_bytes());
    let tint = hash[0] % 6;
    let words: Vec<Vec<char>> = name
        .split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_alphabetic()).collect::<Vec<_>>())
        .filter(|w| !w.is_empty())
        .collect();
    let initials: String = match words.as_slice() {
        [first, second, ..] => first[..1]
            .iter()
            .chain(&second[..1])
            .flat_map(|c| c.to_uppercase())
            .collect(),
        [only] if only.len() >= 2 => only[..1]
            .iter()
            .flat_map(|c| c.to_uppercase())
            .chain(only[1..2].iter().flat_map(|c| c.to_lowercase()))
            .collect(),
        _ => format!("{:02X}", hash[0]),
    };
    (initials, tint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_take_two_initials_then_two_letters_then_the_hash() {
        assert_eq!(face("r1", "Gabriel Souza").0, "GS");
        assert_eq!(face("r1", "Design").0, "De");
        assert_eq!(face("r1", "Fiote-3").0, "Fi");
        assert_eq!(face("r1", "Érica lima").0, "ÉL");
        let hashed = face("r-abc", "3 !").0;
        assert_eq!(hashed.len(), 2);
        assert!(
            hashed
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())
        );
        assert_eq!(face("r-abc", "").0, hashed);
        assert_eq!(face("r-abc", "x").0, hashed);
        assert!(face("r-abc", "").1 < 6);
        assert_eq!(face("r-abc", "Ana").1, face("r-abc", "Bia").1);
    }

    #[test]
    fn the_most_urgent_activity_comes_first() {
        let row = ThreadRow {
            participants: vec![
                Participant {
                    activity: Activity::Working,
                    ..Default::default()
                },
                Participant {
                    activity: Activity::Asked,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(row.activity(), Activity::Asked);
        assert!(row.activity().needs_you());
        assert!(Activity::Writing.moves());
        assert!(!Activity::Waiting.moves());
    }
}
