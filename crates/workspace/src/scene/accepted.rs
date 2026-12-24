use super::{Command, Cx};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Accepted edits and measurements";
pub const CLOSE: &str = "Close accepted edits";
pub const REQUEST: &str = "Request UID";
pub const FIND: &str = "Find accepted receipt";
pub const RECOVER: &str = "Recover last accepted receipt";
pub const PUBLISH: &str = "Publish placement coordinates";
pub const COPY: &str = "Publish another copy";
pub const UNDO: &str = "Undo the accepted edit";
pub const MEASURE: &str = "Measure distance from origin";
pub const SAVE_FIRST: &str = "Save the draft to publish another operation.";
pub const INTERRUPT: &str = "Publish a copy and interrupt its reply";
pub const RETRY: &str = "Retry the same request";
pub const HOLD: &str = "Hold a distance measurement";
pub const DELIVER: &str = "Finish the held measurement";
pub const CANCEL: &str = "Cancel the held measurement";

pub const OPENED: &str = "Published edits return a durable receipt.";
pub const RECOVERED: &str = "Recovered the stored receipt.";
pub const PUBLISHED: &str = "Published the scene edit and stored its receipt.";
pub const SAVE_TO_MEASURE: &str = "Save the scene before measuring its published placement.";
pub const RECOVER_FIRST: &str = "Recover the accepted edit first.";
pub const OPEN_SAVED: &str = "Open a saved scene.";
pub const SAVE_SCENE_FIRST: &str = "Save the scene first.";
pub const DISCARDED: &str = "Discarded the late measurement. Its captured generation is obsolete.";
pub const RECOVERED_ORIGINAL: &str = "Recovered the original receipt.";
pub const NO_PENDING: &str = "No interrupted request.";
pub const HELD: &str =
    "Measurement held. Run a newer measurement or edit the placement, then finish this one.";
pub const NO_HELD: &str = "No held measurement.";
pub const CANCELLED: &str = "Cancelled the held measurement.";

pub fn interrupted(request: &str) -> String {
    format!("Reply interrupted after publication. Retry the same request to recover {request}.")
}

pub fn measured(metres: f64) -> String {
    format!("Measured distance from the scene origin: {metres:.6} m.")
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub enum Actor {
    Local,
    Fiote { agent: Arc<str>, thread: Arc<str> },
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Receipt {
    pub actor: Actor,
    pub effect: Arc<str>,
    pub request: Arc<str>,
    pub slot: Arc<str>,
    pub revision: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Measurement {
    pub metres: f64,
    pub generation: Arc<str>,
    pub source: Arc<str>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    pub receipt: Option<Receipt>,
    pub measurement: Option<Measurement>,
    pub clean: bool,
    pub selected: bool,
    pub can_copy: bool,
    pub can_undo: bool,
    pub pending: bool,
    pub held: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[schemars(description = "What the user asked of the section.")]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum Action {
    #[schemars(description = "The receipt of the request typed.")]
    Find {
        request: String,
    },
    Recover,
    #[schemars(description = "Publish the selected placement at the coordinates typed.")]
    Move {
        metres: [String; 3],
    },
    Copy,
    Undo,
    Measure,
    #[schemars(description = "Publish another copy, and lose the reply (the Showoff).")]
    Interrupt,
    #[schemars(description = "Send the request whose reply was lost again.")]
    Retry,
    #[schemars(description = "Begin a measurement and hold it (the Showoff).")]
    Hold,
    #[schemars(description = "Finish the held measurement.")]
    Deliver,
    #[schemars(description = "Cancel the held measurement.")]
    Cancel,
}

pub fn describe(r: &Receipt) -> String {
    let actor = match &r.actor {
        Actor::Local => "Local operator".to_string(),
        Actor::Fiote { agent, thread } => format!("Fiote {agent} · thread {thread}"),
    };
    format!(
        "{actor} · {}\n{}\nSlot {}\nAccepted {}",
        r.effect, r.request, r.slot, r.revision
    )
}

pub fn distance(m: &Measurement) -> String {
    format!(
        "Distance from origin: {:.6} m\nGeneration {}\nSource {}",
        m.metres, m.generation, m.source
    )
}

pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool, showcase: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.accepted).unwrap_or(false);
        w.set(st.accepted, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    if let Some(r) = &v.receipt {
        look::paragraph(w, page, BODY, INK, &describe(r));
    }
    if let Some(m) = &v.measurement {
        look::paragraph(w, page, BODY, INK, &distance(m));
    }
    look::label(w, page, SMALL, MUTED, REQUEST);
    let request = look::input(
        w,
        page,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        REQUEST,
        "",
        super::MAX_FIELD,
    );
    let find = cx.clone();
    look::button(w, page, FIND, move |w| {
        let request = look::field_text(w, request);
        find.send(w, Command::Accepted(Action::Find { request }));
    });
    cx.button(w, page, RECOVER, Command::Accepted(Action::Recover));
    if v.pending {
        cx.button(w, page, RETRY, Command::Accepted(Action::Retry));
    }
    if v.clean && v.selected && !v.pending {
        let publish = cx.clone();
        look::button(w, page, PUBLISH, move |w| {
            let metres = publish.coordinates(w);
            publish.send(w, Command::Accepted(Action::Move { metres }));
        });
        if v.can_copy {
            cx.button(w, page, COPY, Command::Accepted(Action::Copy));
        }
        if v.can_undo {
            cx.button(w, page, UNDO, Command::Accepted(Action::Undo));
        }
        cx.button(w, page, MEASURE, Command::Accepted(Action::Measure));
        if showcase {
            if v.can_copy {
                cx.button(w, page, INTERRUPT, Command::Accepted(Action::Interrupt));
            }
            if !v.held {
                cx.button(w, page, HOLD, Command::Accepted(Action::Hold));
            }
        }
    }
    if v.held {
        cx.button(w, page, DELIVER, Command::Accepted(Action::Deliver));
        cx.button(w, page, CANCEL, Command::Accepted(Action::Cancel));
    }
    if !v.clean {
        look::paragraph(w, page, BODY, MUTED, SAVE_FIRST);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt(actor: Actor) -> Receipt {
        Receipt {
            actor,
            effect: "Moved".into(),
            request: "request_1".into(),
            slot: "slot_1".into(),
            revision: "sha256:ab".into(),
        }
    }

    #[test]
    fn a_receipt_names_its_actor_effect_request_slot_and_revision() {
        assert_eq!(
            describe(&receipt(Actor::Local)),
            "Local operator · Moved\nrequest_1\nSlot slot_1\nAccepted sha256:ab"
        );
        let fiote = Actor::Fiote {
            agent: "r_a".into(),
            thread: "r_t".into(),
        };
        assert!(describe(&receipt(fiote)).starts_with("Fiote r_a · thread r_t · Moved\n"));
    }

    #[test]
    fn a_distance_is_said_to_the_micrometre() {
        let m = Measurement {
            metres: 1.5,
            generation: "job_1".into(),
            source: "sha256:ab".into(),
        };
        assert_eq!(
            distance(&m),
            "Distance from origin: 1.500000 m\nGeneration job_1\nSource sha256:ab"
        );
        assert_eq!(
            measured(0.25),
            "Measured distance from the scene origin: 0.250000 m."
        );
    }
}
