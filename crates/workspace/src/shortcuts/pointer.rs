use super::{EditorState, capture};
use crate::keys::{Chord, ModKey, m};
use crate::model::Model;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::vocab::Mods;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub const KEY_PROMPT: &str = "press a key combination…";
pub const MOUSE_PROMPT: &str = "hold a modifier and press a mouse button…";
pub const HELP: &str = "Choose the modifiers, then the mouse button. Holding Ctrl, Alt or Super while pressing a button's name takes the held modifiers instead. A combination that moves or resizes items now cannot be pressed here, so choose it with the modifiers.";

pub const BUTTONS: [(&str, &str); 5] = [
    ("MouseLeft", "Left button"),
    ("MouseRight", "Right button"),
    ("MouseMiddle", "Middle button"),
    ("MouseBack", "Back button"),
    ("MouseForward", "Forward button"),
];
pub const MODIFIERS: [(u8, &str); 5] = [
    (m::MOD, "Mod"),
    (m::CTRL, "Ctrl"),
    (m::ALT, "Alt"),
    (m::SHIFT, "Shift"),
    (m::SUPER, "Super"),
];

pub fn prompt(mouse: bool) -> &'static str {
    if mouse { MOUSE_PROMPT } else { KEY_PROMPT }
}

pub struct PointerCapture {
    pub mods: Signal<u8>,
    held: Cell<Option<u8>>,
}

impl std::fmt::Debug for PointerCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PointerCapture").finish_non_exhaustive()
    }
}

impl PointerCapture {
    pub fn of(w: &mut World) -> Rc<PointerCapture> {
        if let Some(p) = w.ext::<PointerCapture>() {
            return p;
        }
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let p = w.within(scope, |w| {
            Rc::new(PointerCapture {
                mods: w.signal(m::MOD),
                held: Cell::new(None),
            })
        });
        w.set_ext(p.clone());
        p
    }
}

pub fn held(mods: u32, mk: ModKey) -> Option<u8> {
    let mut bits = 0u8;
    for (wire, bit) in [
        (Mods::SHIFT, m::SHIFT),
        (Mods::CTRL, m::CTRL),
        (Mods::ALT, m::ALT),
        (Mods::SUPER, m::SUPER),
    ] {
        if mods & wire != 0 {
            bits |= bit;
        }
    }
    if bits & (m::CTRL | m::ALT | m::SUPER) == 0 {
        return None;
    }
    let physical = match mk {
        ModKey::Super => m::SUPER,
        ModKey::Alt => m::ALT,
    };
    if bits & physical != 0 {
        bits = (bits & !physical) | m::MOD;
    }
    Some(bits)
}

pub fn choices(w: &mut World, cap: NodeIdx, st: &Rc<EditorState>, model: &Rc<Model>) {
    let state = PointerCapture::of(w);
    look::paragraph(w, cap, SMALL, MUTED, HELP);
    let row = look::row(w, cap, 6.0);
    for (bit, name) in MODIFIERS {
        let mods = state.mods;
        look::toggle(
            w,
            row,
            move |w| -> Arc<str> {
                format!(
                    "{name}: {}",
                    if w.get(mods) & bit != 0 {
                        look::tr(look::Tr::On)
                    } else {
                        look::tr(look::Tr::Off)
                    }
                )
                .into()
            },
            move |w| {
                let now = w.peek(mods).unwrap_or(m::MOD);
                w.set(mods, now ^ bit);
            },
        );
    }
    let row = look::row(w, cap, 6.0);
    for (key, name) in BUTTONS {
        let (s, e, md) = (state.clone(), st.clone(), model.clone());
        let b = look::button(w, row, name, move |w| {
            let chosen = w.peek(s.mods).unwrap_or(m::MOD);
            let mods = s.held.take().unwrap_or(chosen);
            capture(w, &e, &md, Chord::new(mods, key));
        });
        let (s, e) = (state.clone(), st.clone());
        w.rows.handlers.entry(b).or_default().press = Some(Rc::new(
            move |w: &mut World, _n: NodeIdx, _at: [f32; 2], _clicks: u8, mods: Mods| {
                let mk = w.peek(e.draft).map(|d| d.mod_key).unwrap_or_default();
                s.held.set(held(mods.0, mk));
            },
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_takes_its_held_modifiers_and_a_plain_click_takes_none() {
        assert_eq!(held(0, ModKey::Super), None);
        assert_eq!(
            held(Mods::SHIFT, ModKey::Super),
            None,
            "Shift alone is an ordinary click"
        );
        assert_eq!(held(Mods::SUPER, ModKey::Super), Some(m::MOD));
        assert_eq!(held(Mods::SUPER, ModKey::Alt), Some(m::SUPER));
        assert_eq!(
            held(Mods::ALT | Mods::SHIFT, ModKey::Alt),
            Some(m::MOD | m::SHIFT)
        );
        assert_eq!(held(Mods::CTRL, ModKey::Super), Some(m::CTRL));
    }

    #[test]
    fn every_offered_button_is_a_mouse_key_of_the_rules() {
        for (key, _) in BUTTONS {
            assert!(crate::keys::MOUSE.contains(&key));
            assert!(Chord::new(m::MOD, key).is_mouse());
        }
    }
}
