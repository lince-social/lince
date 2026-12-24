mod live;
pub(super) use live::install;

use super::{Command, Cx, MAX_FIELD};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::sync::Arc;

pub const OPEN: &str = "Second presentation";
pub const CLOSE: &str = "Close second presentation";
pub const OPEN_EXAMPLE: &str = "Open the parts board";
pub const REOPEN: &str = "Reopen the parts board";
pub const APPLY_X: &str = "Apply typed x";
pub const POPULATION: &str = "Open a second view of 10,000 occurrences";

pub const OPENED: &str =
    "One content in two presentations, each with its own anchor, layout and focus.";
pub const READY: &str =
    "Opened the parts board on the one store, presented on a surface anchored to Part 1.";
pub const PINNED: &str = "Pinned the HUD: a second presentation of the same content.";
pub const PLACED: &str = "Placed the surface on Part 1.";
pub const POPULATED: &str = "Opened a second view of 10,000 occurrences.";
pub const NO_INPUT: &str = "No presentation has input.";
pub const ALREADY_OPEN: &str = "That presentation is already open.";
pub const NOT_OPEN: &str = "That presentation is not open.";
pub const NO_BOARD: &str = "Open the parts board first.";
pub const NOTHING_TO_REOPEN: &str = "No parts board to reopen. Open it first.";
pub const NO_OCCURRENCE: &str = "Part is unavailable.";
pub const SELECT_FIRST: &str = "Select a part in the presentation that has input first.";
pub const NOT_A_NUMBER: &str = "Type the coordinate as a decimal number.";
pub const SHOWOFF_ONLY: &str = "Open the Showoff workspace.";

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[schemars(description = "A presentation of the board.")]
#[serde(rename_all = "kebab-case")]
pub enum Which {
    #[schemars(description = "Anchored to Part 1 in the model.")]
    Surface,
    #[schemars(description = "Pinned to the view.")]
    Hud,
}

impl Which {
    pub const ALL: [Which; 2] = [Which::Surface, Which::Hud];

    pub fn name(self) -> &'static str {
        match self {
            Which::Surface => "Surface",
            Which::Hud => "HUD",
        }
    }

    pub fn the(self) -> &'static str {
        match self {
            Which::Surface => "the surface",
            Which::Hud => "the HUD",
        }
    }

    pub fn other(self) -> Which {
        match self {
            Which::Surface => Which::Hud,
            Which::Hud => Which::Surface,
        }
    }
}

pub fn selected(which: Which, name: &str) -> String {
    format!("{} selected {name}.", capital(which.the()))
}

pub fn input_to(which: Which) -> String {
    format!("Input goes to {}.", which.the())
}

pub fn typed(which: Which, name: &str, x: &str) -> String {
    format!("Typed on {}: {name} is at x = {x} m.", which.the())
}

pub fn closed(which: Which, remaining: Option<Which>) -> String {
    match remaining {
        Some(other) => format!(
            "Closed {}. {} keeps its lease.",
            which.the(),
            capital(other.the())
        ),
        None => format!(
            "Closed {}. No presentation remains: its lease was released after its last frame; the content is untouched.",
            which.the()
        ),
    }
}

pub fn reopened(open: &[Which]) -> String {
    match open {
        [] => "Reopened the parts board: no presentation is open.".to_string(),
        [one] => format!(
            "Reopened the parts board: {} is open where it was.",
            one.the()
        ),
        _ => {
            let names: Vec<&str> = open.iter().map(|w| w.the()).collect();
            format!(
                "Reopened the parts board: {} are open where they were.",
                names.join(" and ")
            )
        }
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Store {
    pub placements: usize,
    pub seen: u64,
    pub revision: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Occurrence {
    pub name: Arc<str>,
    pub key: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Presented {
    pub anchor: Option<[f64; 3]>,
    pub readout: Vec<Arc<str>>,
    pub which: Which,
    pub open: bool,
    pub has_input: bool,
    pub lines: Vec<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Target {
    pub which: Which,
    pub name: Arc<str>,
    pub x: Arc<str>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    #[serde(skip)]
    pub pictures: Vec<Arc<lince_content::media::ScaleView>>,
    pub store: Option<Store>,
    pub occurrences: Vec<Occurrence>,
    pub presentations: Vec<Presented>,
    pub input: Option<Which>,
    pub target: Option<Target>,
    pub leases: Vec<Arc<str>>,
    pub population: Vec<Arc<str>>,
    pub note: Option<Arc<str>>,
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
    #[schemars(
        description = "A new store holding the board, presented on the surface, in place of the one there."
    )]
    Open,
    #[schemars(
        description = "Opens the store again, reading nothing but it and what the presentations chose."
    )]
    Reopen,
    #[schemars(description = "Opens presentation `which` where it belongs.")]
    Present {
        which: Which,
    },
    Close {
        which: Which,
    },
    #[schemars(description = "Presentation `which` selects the part `key`: its own focus.")]
    Select {
        which: Which,
        key: Arc<str>,
    },
    #[schemars(description = "Typed input goes to `which`.")]
    Input {
        which: Which,
    },
    #[schemars(
        description = "The x of the part selected by the presentation that has input, as typed, metres."
    )]
    Type {
        x: String,
    },
    #[schemars(description = "A population of 10,000 occurrences in one view, then two.")]
    Population,
    Cameras(usize),
}

pub fn store_line(s: &Store) -> String {
    format!(
        "Parts board: {} placements · revision {} · {}",
        s.placements, s.seen, s.revision
    )
}

pub fn select_caption(which: Which, name: &str) -> String {
    format!("{}: select {name}", which.name())
}

pub fn input_caption(which: Which) -> String {
    format!("Give input to {}", which.the())
}

pub fn close_caption(which: Which) -> String {
    format!("Close {}", which.the())
}

pub fn present_caption(which: Which) -> &'static str {
    match which {
        Which::Surface => "Place the surface",
        Which::Hud => "Pin the HUD",
    }
}

pub fn x_label(name: &str) -> String {
    format!("X of {name} (m)")
}

pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.presentations).unwrap_or(false);
        w.set(st.presentations, now);
        said.say(w, OPENED);
    });
    if !open {
        return;
    }
    cx.button(w, page, OPEN_EXAMPLE, Command::Presentations(Action::Open));
    if let Some(note) = &v.note {
        look::paragraph(w, page, SMALL, MUTED, note);
    }
    cx.button(w, page, REOPEN, Command::Presentations(Action::Reopen));
    if let Some(store) = &v.store {
        look::paragraph(w, page, BODY, INK, &store_line(store));
        for p in &v.presentations {
            if !p.open {
                cx.button(
                    w,
                    page,
                    present_caption(p.which),
                    Command::Presentations(Action::Present { which: p.which }),
                );
                continue;
            }
            for line in &p.lines {
                look::label(w, page, SMALL, INK, line);
            }
            for o in &v.occurrences {
                cx.button(
                    w,
                    page,
                    &select_caption(p.which, &o.name),
                    Command::Presentations(Action::Select {
                        which: p.which,
                        key: o.key.clone(),
                    }),
                );
            }
            if !p.has_input {
                cx.button(
                    w,
                    page,
                    &input_caption(p.which),
                    Command::Presentations(Action::Input { which: p.which }),
                );
            }
            cx.button(
                w,
                page,
                &close_caption(p.which),
                Command::Presentations(Action::Close { which: p.which }),
            );
        }
        let input = v.input.map_or_else(|| NO_INPUT.to_string(), input_to);
        look::label(w, page, SMALL, INK, &input);
        if let Some(t) = &v.target {
            let label = x_label(&t.name);
            look::label(w, page, SMALL, MUTED, &label);
            let field = look::input(
                w,
                page,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                &label,
                &t.x,
                MAX_FIELD,
            );
            let typed = cx.clone();
            look::button(w, page, APPLY_X, move |w| {
                let x = look::field_text(w, field);
                typed.send(w, Command::Presentations(Action::Type { x }));
            });
        }
        for line in &v.leases {
            look::label(w, page, SMALL, INK, line);
        }
    }
    cx.button(
        w,
        page,
        POPULATION,
        Command::Presentations(Action::Population),
    );
    if !v.pictures.is_empty() {
        for (label, count) in [
            ("One grid view", 1),
            ("Two grid views", 2),
            ("Eight grid views", 8),
            ("Close grid", 0),
        ] {
            cx.button(
                w,
                page,
                label,
                Command::Presentations(Action::Cameras(count)),
            );
        }
    }
    for line in &v.population {
        look::label(w, page, SMALL, INK, line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presentations_read_plainly() {
        assert_eq!(select_caption(Which::Hud, "Part 3"), "HUD: select Part 3");
        assert_eq!(input_caption(Which::Surface), "Give input to the surface");
        assert_eq!(close_caption(Which::Hud), "Close the HUD");
        assert_eq!(
            selected(Which::Surface, "Part 2"),
            "The surface selected Part 2."
        );
        assert_eq!(input_to(Which::Hud), "Input goes to the HUD.");
        assert_eq!(
            typed(Which::Surface, "Part 2", "0.75"),
            "Typed on the surface: Part 2 is at x = 0.75 m."
        );
        assert_eq!(
            closed(Which::Hud, Some(Which::Surface)),
            "Closed the HUD. The surface keeps its lease."
        );
        assert!(closed(Which::Surface, None).starts_with("Closed the surface. No presentation"));
        assert_eq!(
            reopened(&[Which::Surface, Which::Hud]),
            "Reopened the parts board: the surface and the HUD are open where they were."
        );
        assert_eq!(
            reopened(&[Which::Hud]),
            "Reopened the parts board: the HUD is open where it was."
        );
        assert_eq!(
            store_line(&Store {
                placements: 4,
                seen: 1,
                revision: "0123456789ab".into()
            }),
            "Parts board: 4 placements · revision 1 · 0123456789ab"
        );
        assert_eq!(Which::Surface.other(), Which::Hud);
    }
}
