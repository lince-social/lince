//! All visible portraits share their palette's raster and animation. The Program owns the
//! assets, preferences file and media producer. Content only declares demand for a portrait.
pub mod behavior;
pub mod palette;
use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, Role, Semantics},
    style::{LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_controls::look;
pub use palette::Palette;
use serde::{Deserialize, Serialize};
use std::{rc::Rc, sync::Arc};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    Static,
    Animated,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    pub appearance: Appearance,
    pub paused: bool,
    pub reduced_motion: bool,
}

impl Preferences {
    pub fn animated(self) -> bool {
        self.appearance == Appearance::Animated && !self.paused && !self.reduced_motion
    }
}

pub trait Portrait {
    fn draw(&self, w: &mut World, parent: NodeIdx, palette: Palette, animated: bool) -> NodeIdx;
    fn save(&self, w: &mut World, preferences: Preferences, palette: Palette);
}

pub struct Character {
    pub preferences: Signal<Preferences>,
    pub palette: Signal<Palette>,
    pub status: Signal<Arc<str>>,
    pub editing: Signal<bool>,
    host: Rc<dyn Portrait>,
}

impl std::fmt::Debug for Character {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fiote character")
    }
}

impl Character {
    pub fn install(
        w: &mut World,
        host: Rc<dyn Portrait>,
        preferences: Preferences,
        palette: Palette,
        error: Option<String>,
    ) {
        let character = Rc::new(Self {
            preferences: w.signal(preferences),
            palette: w.signal(palette),
            status: w.signal(error.unwrap_or_default().into()),
            editing: w.signal(false),
            host,
        });
        w.set_ext(character);
    }

    pub fn avatar(w: &mut World, parent: NodeIdx) {
        let Some(character) = w.ext::<Self>() else {
            return;
        };
        w.effect(move |w| {
            let palette = w.get(character.palette);
            let preferences = w.get(character.preferences);
            let image = character
                .host
                .draw(w, parent, palette, preferences.animated());
            w.semantics(
                image,
                Semantics {
                    role: Role::Button,
                    name: Some("Customize Fiote colors".into()),
                    ..Default::default()
                },
            );
            let editing = character.editing;
            w.on_click(
                image,
                lince_content::rows::Action::Fn(Rc::new(move |w, _| {
                    w.set(editing, true);
                })),
            );
            w.rows.handlers.entry(image).or_default().focusable = true;
        });
    }

    pub fn settings(w: &mut World, parent: NodeIdx) {
        let Some(character) = w.ext::<Self>() else {
            return;
        };
        let c = character.clone();
        w.effect(move |w| {
            let current = w.get(c.preferences);
            let palette = w.get(c.palette);
            let row = look::row(w, parent, 4.);
            for (label, p) in [
                (
                    "Static Fiote",
                    Preferences {
                        appearance: Appearance::Static,
                        ..current
                    },
                ),
                (
                    "Animated Fiote",
                    Preferences {
                        appearance: Appearance::Animated,
                        ..current
                    },
                ),
                (
                    if current.paused {
                        "Resume animation"
                    } else {
                        "Pause animation"
                    },
                    Preferences {
                        paused: !current.paused,
                        ..current
                    },
                ),
                (
                    if current.reduced_motion {
                        "Reduce motion off"
                    } else {
                        "Reduce motion on"
                    },
                    Preferences {
                        reduced_motion: !current.reduced_motion,
                        ..current
                    },
                ),
            ] {
                let c = c.clone();
                look::button(w, row, label, move |w| c.change(w, p, palette));
            }
            let editing = c.editing;
            look::button(w, parent, "Customize Fiote colors", move |w| {
                let on = w.peek(editing).unwrap_or(false);
                w.set(editing, !on);
            });
            if w.get(editing) {
                let mut fields = Vec::new();
                for (name, rgba) in [
                    ("Fur", palette.fur),
                    ("Fur highlights", palette.light),
                    ("Accent", palette.accent),
                ] {
                    fields.push(look::input(
                        w,
                        parent,
                        LayoutStyle::default().w(Sizing::Fill(1.)),
                        name,
                        &format!("#{:08x}", u32::from_be_bytes(rgba)),
                        9,
                    ));
                }
                let c = c.clone();
                look::button(w, parent, "Apply colors", move |w| {
                    let mut next = palette;
                    for (&n, slot) in
                        fields
                            .iter()
                            .zip([&mut next.fur, &mut next.light, &mut next.accent])
                    {
                        let hex = w.field_text(n).unwrap_or("").trim().trim_start_matches('#');
                        let Some(rgb) = u32::from_str_radix(hex, 16)
                            .ok()
                            .filter(|_| matches!(hex.len(), 6 | 8))
                        else {
                            w.set(
                                c.status,
                                "Use six or eight hexadecimal digits for each color".into(),
                            );
                            return;
                        };
                        *slot = if hex.len() == 6 {
                            (rgb << 8 | 255).to_be_bytes()
                        } else {
                            rgb.to_be_bytes()
                        };
                    }
                    c.change(w, current, next);
                });
            }
        });
        let status = character.status;
        look::status(w, parent, "Fiote appearance", move |w| w.get(status));
    }

    fn change(&self, w: &mut World, p: Preferences, palette: Palette) {
        w.set(self.preferences, p);
        w.set(self.palette, palette);
        self.host.save(w, p, palette);
    }
}

pub fn bubble(w: &mut World, parent: NodeIdx, contents: impl FnOnce(&mut World, NodeIdx)) {
    let panel = balloon(w, parent);
    contents(w, panel);
}

pub fn balloon(w: &mut World, parent: NodeIdx) -> NodeIdx {
    let row = look::row(w, parent, 12.);
    Character::avatar(w, row);
    let panel = w.node(
        row,
        lince_content::rows::NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).pad(16.),
        Visual {
            fill: look::SURFACE,
            border_colour: look::ACCENT,
            border: 1.,
            radius: 18.,
            ..Visual::NONE
        },
    );
    if let Some(c) = w.ext::<Character>() {
        w.effect(move |w| {
            if w.get(c.editing) {
                Character::settings(w, panel);
            }
        });
    }
    panel
}
