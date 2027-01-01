use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::communication::{adapters::AuthKind, connection::Support};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AccountState {
    Found,
    Pending,
    #[default]
    Ready,
    SignInAgain,
    PlanUnavailable,
    Unreachable,
    Answered,
}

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
    #[serde(default)]
    pub tools: Support,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub route: String,
    pub provider: String,
    pub provider_label: String,
    pub auth_method: String,
    pub auth_kind: Option<AuthKind>,
    pub auth_label: String,
    pub endpoint: String,
    pub hint: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub manual_models: Vec<String>,
    #[serde(default)]
    pub catalog_at: Option<String>,
    #[serde(default)]
    pub catalog_stale: bool,
    pub state: AccountState,
    #[serde(default)]
    pub checked_at: Option<String>,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub used_by: Vec<String>,
    pub connection_record: Option<String>,
    #[serde(default)]
    pub models: Vec<ModelChoice>,
    #[serde(default)]
    pub favorites: Vec<String>,
    #[serde(default)]
    pub default_model: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ParticipantKind {
    #[default]
    Person,
    Fiote,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Activity {
    Mentioned,
    Asked,
    Failed,
    Working,
    Writing,
    Waiting,
    Stopped,
    #[default]
    Rest,
}

impl Activity {
    pub fn needs_you(self) -> bool {
        matches!(self, Self::Mentioned | Self::Asked | Self::Failed)
    }

    pub fn moves(self) -> bool {
        matches!(self, Self::Working | Self::Writing)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Participant {
    pub id: String,
    pub name: String,
    pub kind: ParticipantKind,
    #[serde(default)]
    pub picture: Option<String>,
    pub initials: String,
    pub tint: u8,
    #[serde(default)]
    pub activity: Activity,
    #[serde(default)]
    pub replying: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    #[serde(default)]
    pub waiting: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingMessage {
    pub message: String,
    pub fiote: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub reason: String,
    pub repair: Repair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Repair {
    SignIn,
    ChooseModel,
    Retry,
}

const FAILED: [&str; 3] = [
    "Fiote stopped: ",
    "Fiote could not answer: ",
    "Fiote could not start: ",
];

impl Failure {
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
        if let Some(reason) = crate::communication::native::plan_restriction(error) {
            return Self {
                reason: reason.into(),
                repair: Repair::Retry,
            };
        }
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecipientMode {
    #[default]
    Always,
    Mentioned,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipient {
    pub id: String,
    #[serde(default)]
    pub mode: RecipientMode,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadChoice {
    pub fiote: String,
    #[serde(default)]
    pub account: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub fast: bool,
    #[serde(default)]
    pub chat_only: bool,
}

impl ThreadChoice {
    pub fn uses_own_model(&self) -> bool {
        self.account.is_empty() && self.model.is_empty() && self.reasoning.is_none() && !self.fast
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadQuery {
    #[serde(default)]
    pub search: String,
    #[serde(default)]
    pub record: Option<String>,
    #[serde(default)]
    pub participant: Option<String>,
    #[serde(default)]
    pub open_work: bool,
    #[serde(default)]
    pub protein: Option<String>,
    #[serde(default)]
    pub workspace: Option<Vec<String>>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub limit: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProteinChoice {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadRow {
    #[serde(default)]
    pub organ: String,
    #[serde(default)]
    pub organ_name: String,
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub actor_name: String,
    pub thread: String,
    pub title: String,
    #[serde(default)]
    pub quantity: String,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub source_title: String,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub last_activity: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub participants: Vec<Participant>,
    #[serde(default)]
    pub words: String,
    #[serde(default)]
    pub preview: String,
    #[serde(default)]
    pub parent_thread: Option<String>,
    #[serde(default)]
    pub talk: Option<(u8, u8)>,
}

impl ThreadRow {
    pub fn activity(&self) -> Activity {
        self.participants
            .iter()
            .map(|p| p.activity)
            .min()
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadList {
    pub rows: Vec<ThreadRow>,
    pub total: usize,
    #[serde(default)]
    pub me: Option<String>,
    #[serde(default)]
    pub proteins: Vec<ProteinChoice>,
}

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
