use super::*;
use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub struct Keyboard {
    held: BTreeMap<u32, Keysym>,
    masks: [u32; 4],
    pub repeat: RepeatInfo,
}

impl Keyboard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_keymap(&mut self, _: &str) -> Result<(), KeymapError> {
        Err(KeymapError)
    }

    pub fn set_names(&mut self, layout: &str, _: &str, _: &str) -> Result<(), KeymapError> {
        if layout.is_empty() || layout == "us" {
            Ok(())
        } else {
            Err(KeymapError)
        }
    }

    pub fn keymap(&self) -> Option<(u64, Arc<str>)> {
        None
    }
    pub fn serial(&self) -> u64 {
        0
    }
    pub fn masks(&self) -> [u32; 4] {
        self.masks
    }
    pub fn guest_key(&self, keysym: Keysym, mods: Mods) -> Option<(u32, [u32; 4])> {
        Some((keysym, [mods.0, 0, 0, 0]))
    }
    pub fn leds(&self) -> [bool; 3] {
        [false; 3]
    }
    pub fn mods(&self) -> Mods {
        Mods(self.masks[0])
    }
    pub fn set_masks(&mut self, masks: [u32; 4]) -> bool {
        std::mem::replace(&mut self.masks, masks) != masks
    }

    pub fn resolve(&mut self, code: u32, symbol: Keysym, pressed: bool) -> Keysym {
        if pressed {
            self.held.insert(code, symbol);
            symbol
        } else {
            self.held.remove(&code).unwrap_or(symbol)
        }
    }

    pub fn key(&mut self, code: u32, pressed: bool, _: bool) -> Resolved {
        let keysym = self.resolve(code, code, pressed);
        Resolved {
            keysym,
            code,
            pressed,
            mods: self.mods(),
            text: None,
            masks: self.masks,
        }
    }

    pub fn reset_compose(&mut self) {}
    pub fn any_held(&self) -> bool {
        !self.held.is_empty()
    }
    pub fn is_held(&self, code: u32) -> bool {
        self.held.contains_key(&code)
    }
    pub fn release_all(&mut self) -> Vec<Resolved> {
        self.masks = [0; 4];
        let codes: Vec<_> = self.held.keys().copied().collect();
        codes
            .into_iter()
            .map(|code| self.key(code, false, false))
            .collect()
    }

    pub fn arm_repeat(&mut self, _: u32, _: Ns) {}
    pub fn cancel_repeat(&mut self) {}
    pub fn repeat_due(&self) -> Option<Ns> {
        None
    }
    pub fn take_repeat(&mut self, _: Ns) -> Option<(Resolved, Ns)> {
        None
    }
}
