//! Literal substitutions the person actually asked for. Never take a
//! replacement instruction from a provider, tool result or canvas label.
use crate::provider::Message;
use serde_json::Value;

#[derive(Clone, Default)]
pub(crate) struct Request {
    changes: Vec<Change>,
    mixed: bool,
}

#[derive(Clone)]
struct Change {
    source: String,
    button: bool,
    text: String,
}

pub(super) struct Goal {
    pub id: String,
    pub placement: String,
    pub target: Value,
    pub text: String,
}

fn listed(word: &str, choices: &str) -> bool {
    choices.split_ascii_whitespace().any(|w| word == w)
}

fn verb(word: &str) -> bool {
    listed(
        word,
        "change rename replace edit relabel update mude troque altere renomeie substitua edite cambia renombra reemplaza sustituye",
    )
}

fn button(word: &str) -> bool {
    matches!(word, "button" | "control" | "botão" | "botón")
}

fn next_action(words: &[&str]) -> bool {
    match words {
        [first, ..] if verb(first) || button(first) => true,
        ["its" | "the" | "o" | "su" | "el", noun, ..] if button(noun) => true,
        [
            "keep" | "leave" | "save" | "send" | "show" | "use" | "mantenha" | "mantén",
            ..,
        ] => true,
        _ => false,
    }
}

fn trim(word: &str) -> &str {
    word.trim_matches(['"', '\'', '“', '”', '‘', '’', '`'])
}

impl Request {
    pub(crate) fn from_messages(messages: &[Message]) -> Self {
        let Some(Message::User(text) | Message::RichUser { text, .. }) = messages.last() else {
            return Self::default();
        };
        let mut request = Self::default();
        for sentence in text.split(['.', '!', '?', ',', ';', '\n']) {
            let words: Vec<_> = sentence.split_whitespace().collect();
            let lower: Vec<_> = words.iter().map(|w| trim(w).to_lowercase()).collect();
            let words_lc: Vec<_> = lower.iter().map(String::as_str).collect();
            for (i, &word) in words_lc.iter().enumerate() {
                if listed(
                    word,
                    "not don't don’t didn't didn’t never não explain explique explica why if",
                ) || (word == "no" && words_lc.get(i + 1).is_some_and(|w| verb(w)))
                {
                    return Self::default();
                }
                // A request about the format of the answer isn't a second task.
                let rest = &words_lc[i + 1..];
                let format_only = matches!(rest.first(), Some(&("only" | "apenas" | "solo")))
                    && !rest.iter().any(|w| matches!(*w, "to" | "para" | "a"));
                request.mixed |= listed(word, "file files code record records command thread save copy undo move create add delete remove
                    arquivo código registro comando salve copie desfaça crie adicione remova")
                    || (matches!(word, "send" | "envie" | "envía") && !format_only);
            }
            let mut start = 0;
            for end in 0..=words.len() {
                if end < words.len() {
                    // "Milk and honey" is one label, "and its button"
                    // starts a second change to the same item.
                    if !matches!(words_lc[end], "and" | "e" | "y")
                        || !next_action(&words_lc[end + 1..])
                    {
                        continue;
                    }
                }
                request.clause(&words[start..end], &words_lc[start..end]);
                start = end + 1;
            }
        }
        request
    }

    fn clause(&mut self, words: &[&str], lower: &[&str]) {
        let start = match lower.iter().position(|w| verb(w)) {
            Some(i) => i + 1,
            None if !self.changes.is_empty()
                && next_action(lower)
                && lower.iter().take(2).any(|w| button(w)) =>
            {
                0
            }
            _ => return,
        };
        let clause = &lower[start..];
        let separator = clause
            .iter()
            .enumerate()
            .find(|(i, w)| {
                *i > 0 && matches!(**w, "to" | "with" | "as" | "por" | "para" | "a" | "→")
            })
            .map(|(i, _)| (i, i + 1))
            // "rename its button Hide fruit"
            .or_else(|| {
                clause
                    .iter()
                    .position(|w| button(w))
                    .map(|i| (i + 1, i + 1))
            });
        let Some((end, replacement)) = separator else {
            return;
        };
        let mut selector = &clause[..end];
        let linked = selector.iter().any(|w| button(w));
        while matches!(
            selector.first(),
            Some(&("the" | "its" | "o" | "a" | "su" | "el" | "la" | "from"))
        ) {
            selector = &selector[1..];
        }
        let qualifier =
            |w: &str| button(w) || matches!(w, "entry" | "item" | "note" | "label" | "nota");
        if selector.first().is_some_and(|w| qualifier(w)) {
            selector = &selector[1..];
            if matches!(selector.first(), Some(&("for" | "of" | "de"))) {
                selector = &selector[1..];
            }
        }
        if selector.last().is_some_and(|w| qualifier(w)) {
            selector = &selector[..selector.len() - 1];
        }
        let last = match lower {
            [.., "on", "the" | "my" | "this", "list" | "canvas"] => lower.len() - 3,
            [.., "na", "lista"] | [.., "no", "canvas"] => lower.len() - 2,
            [.., "please"] => lower.len() - 1,
            _ => lower.len(),
        };
        if last <= start + replacement {
            return;
        }
        let value = words[start + replacement..last].join(" ");
        let text = trim(&value);
        if text.is_empty() {
            return;
        }
        let source = if selector.is_empty() && linked {
            let Some(note) = self.changes.last() else {
                return;
            };
            note.source.clone()
        } else {
            selector.join(" ")
        };
        if !source.is_empty() {
            self.changes.push(Change {
                source,
                button: linked,
                text: text.into(),
            });
        }
    }

    pub(crate) fn permits_replacement(&self, pieces: &Value) -> bool {
        pieces.as_array().is_none_or(|items| {
            items.iter().all(|p| {
                let Some(from) = p["from_text"].as_str() else {
                    return true;
                };
                let from = from.to_lowercase();
                self.changes
                    .iter()
                    .any(|c| !c.button && c.source == from && p["text"] == c.text)
            })
        })
    }

    pub(crate) fn refers_to(&self, view: &Value) -> bool {
        !self.mixed
            && view["pieces"].as_array().is_some_and(|pieces| {
                pieces.iter().any(|p| {
                    p["id"] != "subject"
                        && p["fiote_can_edit"] == true
                        && p["text"].as_str().is_some_and(|label| {
                            let label = label.trim().to_lowercase();
                            self.changes.iter().any(|c| c.source == label)
                        })
                })
            })
    }

    /// Bind literals to placements only after a current, consented read.
    /// Duplicate names or multiple buttons are ambiguous, even if the model
    /// happened to choose one of the matching IDs.
    pub(super) fn resolve(&self, view: &Value) -> Option<Vec<Goal>> {
        let pieces = view["pieces"].as_array()?;
        let mut goals = Vec::<Goal>::new();
        for change in &self.changes {
            let mut matches = pieces.iter().filter(|p| {
                p["text"]
                    .as_str()
                    .is_some_and(|s| s.trim().to_lowercase() == change.source)
            });
            let mut piece = matches.next()?;
            if matches.next().is_some()
                || piece["id"] == "subject"
                || piece["fiote_can_edit"] != true
            {
                return None;
            }
            if change.button && piece["kind"] != "square" {
                let mut buttons = pieces
                    .iter()
                    .filter(|p| p["kind"] == "square" && p["target"] == piece["id"]);
                piece = buttons.next()?;
                if buttons.next().is_some() {
                    return None;
                }
            }
            let id = piece["id"].as_str()?;
            if id == "subject"
                || piece["fiote_can_edit"] != true
                || goals.iter().any(|g| g.id == id)
            {
                return None;
            }
            goals.push(Goal {
                id: id.to_owned(),
                placement: piece["placement"].as_str()?.to_owned(),
                target: piece["target"].clone(),
                text: change.text.clone(),
            });
        }
        (!goals.is_empty()).then_some(goals)
    }
}
