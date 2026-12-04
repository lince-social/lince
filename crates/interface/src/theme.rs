//! The theme on the Program's side: restored at start, saved as it changes, and handed to what
//! is not Content.
//!
//! The theme is one value in Content's World (`lince_controls::theme::Themes`): the colour scheme,
//! all Sands' values, each Sand type's, and each styled Sand's own. The Customization page changes
//! it; everything on screen restyles in place. This module:
//!
//! - **restores** it: the settings from the saved scene's global setting [`KEY`] ([`saved`], read
//!   before the Content thread starts; [`install`] applies them), and a Sand's own values from its
//!   placement's setting [`ITEM_KEY`] when it is declared ([`declared`], which also gives the Sand
//!   its type, so the type's values reach it);
//! - **saves** it with the Program's settings, at the end of a Content turn in which it changed
//!   (`World::on_turn_end`, never at rest): the settings as [`KEY`], each changed Sand's own values
//!   as [`ITEM_KEY`] of its placement. No undo step, as view state is none;
//! - **gives the canvas its look through the Program's one path** (`background::set`, P-89): the
//!   theme's canvas tokens (background, grid colour, grid spacing and thickness) are the theme's
//!   choices there, set at start and whenever the theme changes, and what the Customization
//!   page's canvas colours editor asks is a workspace's own. `background` saves them and tells
//!   the Stage; nothing here reaches the Stage another way. The pattern token is not drawn yet
//!   (`background`'s note: the grid's strength is render's);
//! - **keeps the tiling window gap** the page saved ([`GAP_KEY`]).
//!
//! Nothing here reads or writes the owner's configuration: the saved scene is the Program's.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::theme::{
    self, ItemStyle, SandStyleKind, ThemeSettings, Token, TokenOverrides, TokenValue,
};
use lince_scene::{Pid, Scene, SceneOp, Text, Value};
use lince_workspace::customization::{self, Ask, CanvasColours};

use crate::adding::Adder;

/// The saved scene's global setting that holds the theme: the settings as JSON.
pub const KEY: &str = "theme";
/// A placement's setting that holds its Sand's own token values, as JSON.
pub const ITEM_KEY: &str = "theme.tokens";
/// The saved scene's global setting that holds the tiling window gap, logical px.
pub const GAP_KEY: &str = "tiling.gap";
/// What the Customization page is told after the gap was saved and given to the Stage
/// (`Stage::set_tiling_gap`, stage DS-120).
pub const GAP_SAVED: &str = "Saved. Tiled workspaces take it now.";
/// A saved theme longer than this is not read.
const MAX_JSON: usize = 256 << 10;

/// What the saved scene holds of the theme.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    /// The settings; `None` when none were saved or they do not read (the default theme then).
    pub settings: Option<ThemeSettings>,
    /// The tiling window gap.
    pub gap: u16,
    /// The scene holds a gap: the Stage takes it over the gaps of the saved arrangements.
    pub gap_set: bool,
}

/// The Program's part of the theme, a World extension.
pub struct Kept {
    adder: Option<Adder>,
    /// The placement of each styled Sand declared.
    pids: RefCell<BTreeMap<ItemId, Pid>>,
}

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Kept")
            .field("sands", &self.pids.borrow().len())
            .finish_non_exhaustive()
    }
}

fn global<'a>(scene: &'a Scene, key: &str) -> Option<&'a Value> {
    scene.settings.get(&(Pid::NIL, Text::from(key)))
}

/// The settings a saved JSON text holds, if it reads and every value is inside its token's range.
pub fn settings_of(json: &str) -> Option<ThemeSettings> {
    if json.len() > MAX_JSON {
        return None;
    }
    serde_json::from_str::<ThemeSettings>(json)
        .ok()
        .filter(ThemeSettings::validate)
}

/// A Sand's own values a saved JSON text holds, likewise.
pub fn tokens_of(json: &str) -> Option<TokenOverrides> {
    if json.len() > MAX_JSON {
        return None;
    }
    serde_json::from_str::<TokenOverrides>(json)
        .ok()
        .filter(TokenOverrides::validate)
}

/// What `scene` holds of the theme. Called off the Content thread, before it starts.
pub fn saved(scene: &Scene) -> Saved {
    let settings = match global(scene, KEY) {
        Some(Value::Text(json)) => settings_of(json),
        _ => None,
    };
    let gap = match global(scene, GAP_KEY) {
        Some(Value::Int(g)) => u16::try_from(*g)
            .ok()
            .filter(|g| *g <= customization::MAX_GAP),
        _ => None,
    };
    Saved {
        settings,
        gap: gap.unwrap_or(0),
        gap_set: gap.is_some(),
    }
}

/// Gives the Stage thread the user's tiling window gap.
fn stage_gap(adder: Option<&Adder>, gap: u16) {
    if let Some(adder) = adder {
        let job: crate::desktop_settings::StageJob =
            Box::new(move |stage: &mut dyn crate::desktop_settings::StageSide| {
                stage.take_tiling_gap(gap)
            });
        let _ = adder.desktop(job);
    }
}

/// The type whose values a store kind takes (the product's Sand types; whatever is none of them
/// is styled as a Square, as before). `None`: a Castle the old interface spawned without a Sand
/// type, which kept its own frame — the Protein Castle, the Extension Editor and Dropdown Sand,
/// the relation rules and the Source view. The views of a Record (a Record view, a window's
/// Record, the creation form, which shows its Record in place once made) are Records.
pub fn style_kind(kind: &str) -> Option<SandStyleKind> {
    use crate::records::{DROPDOWN, EXTENSIONS, PROTEIN, RULES};
    Some(match kind {
        "sands.text" => SandStyleKind::Text,
        "sands.editable" => SandStyleKind::EditableText,
        "life.time-castle" => SandStyleKind::TimeCastle,
        k if k.starts_with("fiote.") => SandStyleKind::Fiote,
        PROTEIN | EXTENSIONS | DROPDOWN | RULES | crate::insight::SOURCE => return None,
        k if k.starts_with("records.") => SandStyleKind::Record,
        _ => SandStyleKind::Square,
    })
}

/// Installs the theme: `saved` applied (everything built from here on is drawn with it), and what
/// changes saved through `adder` (`None`: nothing is saved, as in a run without a journal).
pub fn install(w: &mut World, saved: Saved, adder: Option<Adder>) -> Rc<Kept> {
    if let Some(k) = w.ext::<Kept>() {
        return k;
    }
    let kept = Rc::new(Kept {
        adder,
        pids: RefCell::new(BTreeMap::new()),
    });
    w.set_ext(kept.clone());
    let themes = theme::themes(w);
    if let Some(settings) = saved.settings {
        themes.restore(w, settings);
    }
    crate::background::set(w, None, theme_canvas(&themes));
    outline(kept.adder.as_ref(), &themes);
    let page = customization::state(w);
    w.set(page.gap, saved.gap);
    if saved.gap_set {
        stage_gap(kept.adder.as_ref(), saved.gap);
    }
    page.set_canvas_source(Rc::new(|w: &World, stage: u8| {
        crate::workspace::pid_of_stage(w, stage).map_or_else(CanvasColours::default, |pid| {
            let own = crate::background::saved(w, Some(pid));
            CanvasColours {
                background: own.background,
                grid: own.grid,
            }
        })
    }));
    let k = kept.clone();
    w.on_turn_end(Rc::new(move |w: &mut World| {
        let unsaved = themes.take_unsaved();
        let asks = page.take_asks();
        if !unsaved.theme && unsaved.items.is_empty() && asks.is_empty() {
            return;
        }
        let mut ops = Vec::new();
        if unsaved.theme {
            crate::background::set(w, None, theme_canvas(&themes));
            outline(k.adder.as_ref(), &themes);
            if let Ok(json) = serde_json::to_string(&themes.settings_now()) {
                ops.push(SceneOp::Setting {
                    pid: Pid::NIL,
                    key: Text::from(KEY),
                    value: Some(Value::Text(Text::from(json.as_str()))),
                });
            }
        }
        for item in unsaved.items {
            let Some(pid) = k.pids.borrow().get(&item).copied() else {
                continue;
            };
            let own = themes.item(item).own;
            let value = if own.0.is_empty() {
                None
            } else {
                serde_json::to_string(&own)
                    .ok()
                    .map(|json| Value::Text(Text::from(json.as_str())))
            };
            ops.push(SceneOp::Setting {
                pid,
                key: Text::from(ITEM_KEY),
                value,
            });
            w.report_operation(
                item,
                if own.0.is_empty() {
                    "reset an appearance"
                } else {
                    "set an appearance"
                },
            );
        }
        for ask in asks {
            match ask {
                Ask::TilingGap(gap) => {
                    ops.push(SceneOp::Setting {
                        pid: Pid::NIL,
                        key: Text::from(GAP_KEY),
                        value: Some(Value::Int(i64::from(gap))),
                    });
                    stage_gap(k.adder.as_ref(), gap);
                    w.set(page.gap_status, std::sync::Arc::from(GAP_SAVED));
                }
                Ask::Canvas { workspace, colours } => {
                    if let Some(pid) = crate::workspace::pid_of_stage(w, workspace) {
                        set_own_colours(w, pid, colours);
                    }
                }
                Ask::ResetCanvas => {
                    for pid in crate::workspace::saved_pids(w) {
                        set_own_colours(w, pid, CanvasColours::default());
                    }
                }
            }
        }
        if let Some(adder) = k.adder.as_ref().filter(|_| !ops.is_empty()) {
            adder.record(ops);
        }
    }));
    kept
}

/// A store item was declared: it takes its type's values, and its own as its placement saved
/// them. Declared again (its workspace shown again), it keeps what it has.
pub fn declared(w: &mut World, item: ItemId, pid: Pid, kind: &str, settings: &[(Text, Value)]) {
    let Some(kept) = w.ext::<Kept>() else { return };
    if kept.pids.borrow_mut().insert(item, pid).is_some() {
        return;
    }
    let own = settings
        .iter()
        .find(|(k, _)| &**k == ITEM_KEY)
        .and_then(|(_, v)| {
            if let Value::Text(json) = v {
                tokens_of(json)
            } else {
                None
            }
        })
        .unwrap_or_default();
    let themes = theme::themes(w);
    themes.restore_item(
        w,
        item,
        ItemStyle {
            kind: style_kind(kind),
            own,
        },
    );
}

/// Items removed: their parts of the theme go.
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(kept) = w.ext::<Kept>() else { return };
    kept.pids.borrow_mut().retain(|i, _| !items.contains(i));
    theme::themes(w).forget(items);
}

/// The theme's canvas tokens as the canvas background's choices.
fn theme_canvas(themes: &theme::Themes) -> crate::background::Canvas {
    let colour = |token: Token| match themes.resolve(None, token).0 {
        TokenValue::Color([r, g, b, _]) => Some([r, g, b]),
        TokenValue::Number(_) => None,
    };
    let number = |token: Token| match themes.resolve(None, token).0 {
        TokenValue::Number(n) => Some(n),
        TokenValue::Color(_) => None,
    };
    crate::background::Canvas {
        background: colour(Token::CanvasBackground),
        grid: colour(Token::CanvasGrid),
        spacing: number(Token::GridSpacing),
        thickness: number(Token::GridThickness),
        pattern: number(Token::CanvasPattern),
    }
}

/// Gives the Stage the theme's "Accent and focus" for the selection's outlines and the live
/// rectangle (the old interface drew them in `Token::Accent`).
fn outline(adder: Option<&Adder>, themes: &theme::Themes) {
    if let (Some(adder), TokenValue::Color([r, g, b, a])) =
        (adder, themes.resolve(None, Token::Accent).0)
    {
        adder.outline(lince_content::style::rgba(r, g, b, a));
    }
}

/// Saved workspace `pid`'s own background and grid colours (its other choices stay).
fn set_own_colours(w: &mut World, pid: Pid, colours: CanvasColours) {
    let mut own = crate::background::saved(w, Some(pid));
    if (own.background, own.grid) == (colours.background, colours.grid) {
        return;
    }
    own.background = colours.background;
    own.grid = colours.grid;
    crate::background::set(w, Some(pid), own);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_controls::theme::ColorScheme;

    #[test]
    fn the_saved_theme_comes_back_and_what_does_not_read_is_the_default() {
        let mut settings = ThemeSettings {
            scheme: ColorScheme::Moss,
            ..Default::default()
        };
        settings
            .global
            .set(Token::Accent, TokenValue::Color([1, 2, 3, 255]));
        settings
            .kinds
            .entry(SandStyleKind::Record)
            .or_default()
            .set(Token::Roundness, TokenValue::Number(12.0));
        let json = serde_json::to_string(&settings).expect("the theme as JSON");
        assert_eq!(settings_of(&json), Some(settings));
        assert_eq!(settings_of("{"), None);
        assert_eq!(
            settings_of(r#"{"scheme":"Dark","global":{"Padding":{"Number":999.0}},"kinds":{}}"#),
            None
        );
        let mut own = TokenOverrides::default();
        own.set(Token::SandInk, TokenValue::Color([9, 8, 7, 255]));
        let json = serde_json::to_string(&own).expect("the values as JSON");
        assert_eq!(tokens_of(&json), Some(own));
    }

    #[test]
    fn a_store_kind_takes_its_sand_type() {
        assert_eq!(style_kind("sands.square"), Some(SandStyleKind::Square));
        assert_eq!(style_kind("sands.text"), Some(SandStyleKind::Text));
        assert_eq!(
            style_kind("sands.editable"),
            Some(SandStyleKind::EditableText)
        );
        assert_eq!(
            style_kind("life.time-castle"),
            Some(SandStyleKind::TimeCastle)
        );
        assert_eq!(style_kind("fiote.dashboard"), Some(SandStyleKind::Fiote));
        assert_eq!(style_kind("todo"), Some(SandStyleKind::Square));
        assert_eq!(
            style_kind("records.record-view"),
            Some(SandStyleKind::Record)
        );
        assert_eq!(
            style_kind("records.record-castle"),
            Some(SandStyleKind::Record)
        );
        for kind in [
            "records.protein-castle",
            "records.extensions",
            "records.dropdown",
            "records.relation-rules",
            "insight.source",
        ] {
            assert_eq!(style_kind(kind), None);
        }
    }
}
