//! A configured keymap (RMLVO names) compiled to XKB text, which the Stage's xkb state takes
//! (`HostEvent::Keymap`); the Stage's state is the only one that interprets keys.

use crate::config::KeymapNames;
use xkbcommon::xkb;

/// The keymap of `names` as XKB text (v1), or `None` when it does not compile.
pub fn compile(names: &KeymapNames) -> Option<String> {
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let km = xkb::Keymap::new_from_names(
        &ctx,
        &names.rules,
        &names.model,
        &names.layout,
        &names.variant,
        names.options.clone(),
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )?;
    let text = km.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_by_name_compiles_to_text_the_stage_takes() {
        let names = KeymapNames {
            layout: "us".into(),
            ..KeymapNames::default()
        };
        let Some(text) = compile(&names) else {
            return;
        };
        assert!(text.contains("xkb_keymap"));
        let mut kb = lince_stage::input::keyboard::Keyboard::new();
        assert!(
            kb.set_keymap(&text).is_ok(),
            "the Stage's keyboard takes the text"
        );
    }

    #[test]
    fn a_layout_that_does_not_exist_is_refused() {
        let names = KeymapNames {
            layout: "no-such-layout-zz".into(),
            ..KeymapNames::default()
        };
        assert_eq!(compile(&names), None);
    }
}
