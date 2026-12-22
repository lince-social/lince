//! What the redesigned Fiote Castle asks of its host: this computer's provider accounts, the
//! sidebar's threads with who is in them and what they are doing, and the choices a thread keeps.
//!
//! These are plain data. The Cell fills them in `crates/cell/src/fiote`; the Castle reads them as
//! the JSON of [`super::Status`].

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::communication::{adapters::AuthKind, connection::Support};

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
    /// The catalog's method ID can be "default" for both keyless and keyed services.
    pub auth_kind: Option<AuthKind>,
    pub auth_label: String,
    pub endpoint: String,
    /// A safe hint of the account, never a secret.
    pub hint: String,
    #[serde(default)]
    pub nickname: String,
    /// Typed identifiers that the current catalog does not confirm.
    #[serde(default)]
    pub manual_models: Vec<String>,
    /// Last successful discovery, independent of test messages or failed refreshes.
    #[serde(default)]
    pub catalog_at: Option<String>,
    #[serde(default)]
    pub catalog_stale: bool,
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
    /// Where Settings can find a saved connection even if no Fiote is
    /// currently using this account. Prefer one in active use.
    pub connection_record: Option<String>,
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
    /// A reply can still be stopped while a question takes precedence in the activity line.
    #[serde(default)]
    pub replying: bool,
    /// Why their latest reply failed and what mends it, when [`Self::activity`] is
    /// [`Activity::Failed`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    /// Whether messages wait for this Fiote in the thread, even while it works on a reply:
    /// "Waits for Design". [`WaitingMessage`] names them.
    #[serde(default)]
    pub waiting: bool,
}

/// A message that waits for a Fiote busy in its thread; that Fiote answers it, with the others
/// waiting, when its reply ends.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingMessage {
    pub message: String,
    pub fiote: String,
}

/// Why a Fiote's reply failed, in plain words, and what mends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// One sentence: "Its sign-in expired."
    pub reason: String,
    pub repair: Repair,
}

/// The action offered beside a failed reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Repair {
    SignIn,
    ChooseModel,
    Retry,
}

/// The words a failed reply ends with, before its error: a model's, an agent program's and one
/// that could not start.
const FAILED: [&str; 3] = [
    "Fiote stopped: ",
    "Fiote could not answer: ",
    "Fiote could not start: ",
];

impl Failure {
    /// The failure a failed reply's text tells: the error after its last "Fiote stopped: " or
    /// like words, else its last paragraph. An expired or refused sign-in, or a missing one,
    /// is mended by signing in. A model refusal belongs to this thread's choices.
    pub fn of_reply(body: &str) -> Self {
        let error = FAILED
            .iter()
            .filter_map(|marker| body.rfind(marker).map(|at| at + marker.len()))
            .max()
            .map_or_else(
                || body.trim().rsplit("\n\n").next().unwrap_or_default(),
                |at| &body[at..],
            )
            .trim();
        let lower = error.to_lowercase();
        let any = |words: &[&str]| words.iter().any(|word| lower.contains(word));
        if any(&[
            "authentication failed",
            "session expired",
            "expired or was revoked",
            "token expired",
            "token has expired",
            "credential is invalid",
            "sign in again",
            "sign in from lince again",
            "reconnect this account",
            "(http 401",
        ]) {
            return Self {
                reason: "Its sign-in expired.".into(),
                repair: Repair::SignIn,
            };
        }
        if any(&[
            "save an api key",
            "browser login",
            "sign in to ",
            "authentication required",
        ]) {
            return Self {
                reason: "It isn't signed in.".into(),
                repair: Repair::SignIn,
            };
        }
        if any(&[
            "the selected model is unavailable",
            "the model or provider address was not found",
            "model_not_found",
            "unsupported_model",
        ]) {
            return Self {
                reason: if lower.contains("provider address") {
                    "Check the model and provider address.".into()
                } else {
                    "This model is unavailable.".into()
                },
                repair: Repair::ChooseModel,
            };
        }
        if any(&["does not authorize", "(http 403"]) {
            return Self {
                reason: "Its account isn't allowed to do this.".into(),
                repair: Repair::SignIn,
            };
        }
        let first = error
            .split_inclusive(". ")
            .next()
            .unwrap_or_default()
            .trim()
            .lines()
            .next()
            .unwrap_or_default()
            .trim();
        let mut reason: String = first.chars().take(200).collect();
        if reason.is_empty() {
            reason = "Its reply was interrupted.".into();
        } else if !reason.ends_with(['.', '!', '?']) {
            reason.push('.');
        }
        Self {
            reason,
            repair: Repair::Retry,
        }
    }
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

/// The model settings and tool access one Fiote uses in one thread.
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
    /// Answer from the conversation with no tools available to the model.
    #[serde(default)]
    pub chat_only: bool,
}

impl ThreadChoice {
    /// A thread can turn tools off independently of the Fiote's model settings.
    pub fn uses_own_model(&self) -> bool {
        self.account.is_empty() && self.model.is_empty() && self.reasoning.is_none() && !self.fast
    }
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
    /// Only threads whose source Record this saved Protein selects: one of
    /// [`ThreadList::proteins`].
    #[serde(default)]
    pub protein: Option<String>,
    /// Only threads whose source Record is one of these: the Records placed in the workspace
    /// the person is in, which the interface knows and the Cell does not.
    #[serde(default)]
    pub workspace: Option<Vec<String>>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub limit: usize,
}

/// A saved Protein the thread list can filter by: one that selects Records.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProteinChoice {
    pub id: String,
    pub title: String,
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
    /// The saved Proteins [`ThreadQuery::protein`] can name, by title.
    #[serde(default)]
    pub proteins: Vec<ProteinChoice>,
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
    fn a_failed_reply_says_why_and_what_mends_it() {
        let failure = |body: &str| Failure::of_reply(body);
        let expired = failure(
            "Half a sentence\n\nFiote stopped: Authentication failed. Reconnect this account. (HTTP 401, invalid_api_key)",
        );
        assert_eq!(
            expired,
            Failure {
                reason: "Its sign-in expired.".into(),
                repair: Repair::SignIn
            }
        );
        assert_eq!(
            failure("Fiote stopped: The ChatGPT session expired or was revoked. Continue with ChatGPT again.").repair,
            Repair::SignIn
        );
        let missing = failure("Fiote could not start: Save an API key for this connection.");
        assert_eq!(missing.reason, "It isn't signed in.");
        assert_eq!(missing.repair, Repair::SignIn);
        let limited = failure(
            "Fiote stopped: The provider is rate limited. Retry later. (HTTP 429, rate_limit)",
        );
        assert_eq!(limited.reason, "The provider is rate limited.");
        assert_eq!(limited.repair, Repair::Retry);
        assert_eq!(
            failure("Fiote could not answer: the model refused").reason,
            "the model refused."
        );
        assert_eq!(failure("").reason, "Its reply was interrupted.");
        let refused = failure(
            "Fiote stopped: The account or workspace does not authorize this request. (HTTP 403)",
        );
        assert_eq!(refused.reason, "Its account isn't allowed to do this.");
        assert_eq!(refused.repair, Repair::SignIn);
        let model = crate::communication::native::http_error(
            reqwest::StatusCode::FORBIDDEN,
            &serde_json::json!({"error":{"code":"model_not_found"}}),
        );
        assert_eq!(failure(&model).repair, Repair::ChooseModel);
        assert_eq!(
            serde_json::to_value(failure(&model)).unwrap()["repair"],
            "choose-model"
        );
        assert_eq!(
            failure("The model or provider address was not found. (HTTP 404)").repair,
            Repair::ChooseModel
        );
        // The wire spells the repair as the Castle reads it.
        assert_eq!(
            serde_json::to_value(&expired).unwrap(),
            serde_json::json!({"reason":"Its sign-in expired.","repair":"sign-in"})
        );
        assert_eq!(
            serde_json::to_value(Repair::Retry).unwrap(),
            serde_json::json!("retry")
        );
    }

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
