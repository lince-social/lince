mod edits;
pub(crate) mod inspect;
pub(crate) mod live;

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

use nucleus::canvas::style::{Style, Tokens};
pub const WORKSPACE_KEY: &str = "workspace.style";
pub const KEY: &str = "theme";
pub const ITEM_KEY: &str = "theme.tokens";
pub const GAP_KEY: &str = "tiling.gap";
pub const GAP_SAVED: &str = "Saved. Tiled workspaces take it now.";
const MAX_JSON: usize = 256 << 10;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    pub settings: Option<ThemeSettings>,
    pub workspaces: BTreeMap<Pid, Style>,
    pub gap: u16,
    pub gap_set: bool,
}

pub struct Kept {
    edits: RefCell<edits::Queue>,
    live: RefCell<live::Live>,
    adder: Option<Adder>,
    pids: RefCell<BTreeMap<ItemId, Pid>>,
    spaces: RefCell<BTreeMap<ItemId, Pid>>,
    layers: RefCell<BTreeMap<Pid, Rc<theme::WorkspaceStyle>>>,
    definitions: RefCell<BTreeMap<Pid, Style>>,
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

pub fn settings_of(json: &str) -> Option<ThemeSettings> {
    if json.len() > MAX_JSON {
        return None;
    }
    serde_json::from_str::<ThemeSettings>(json)
        .ok()
        .filter(ThemeSettings::validate)
}

pub fn tokens_of(json: &str) -> Option<TokenOverrides> {
    if json.len() > MAX_JSON {
        return None;
    }
    serde_json::from_str::<TokenOverrides>(json)
        .ok()
        .filter(TokenOverrides::validate)
}

pub fn overrides(values: &Tokens) -> Result<TokenOverrides, String> {
    let mut result = TokenOverrides::default();
    for (name, raw) in values {
        let token = Token::from_identifier(name).ok_or("Unknown workspace token.")?;
        let value = token.parse(raw).ok_or("Invalid workspace token value.")?;
        result.set(token, value);
    }
    Ok(result)
}

pub fn layer(style: &Style) -> Result<theme::WorkspaceStyle, String> {
    if !style.valid() {
        return Err("Invalid workspace style.".into());
    }
    let mut layer = theme::WorkspaceStyle::default();
    for (name, preset) in &style.themes {
        let scheme = serde_json::from_value::<theme::ColorScheme>(serde_json::Value::String(
            preset.scheme.clone(),
        ))
        .map_err(|_| "Unknown color scheme.")?;
        let tokens = overrides(&preset.tokens)?;
        if style.theme.as_ref() == Some(name) {
            layer.scheme = Some(scheme);
            layer.definition = tokens;
        }
    }
    layer.tokens = overrides(&style.tokens)?;
    Ok(layer)
}

pub fn workspace(scene: &Scene, pid: Pid) -> Result<Style, String> {
    match scene.settings.get(&(pid, WORKSPACE_KEY.into())) {
        None => {
            let old = crate::background::Canvas::of(scene, pid);
            let mut tokens = edits::colour_tokens(CanvasColours {
                background: old.background,
                grid: old.grid,
            });
            for (token, value) in [
                (Token::GridSpacing, old.spacing),
                (Token::GridThickness, old.thickness),
                (Token::CanvasPattern, old.pattern),
            ] {
                if let Some(n) = value {
                    tokens.insert(token.identifier().into(), TokenValue::Number(n).display());
                }
            }
            Ok(Style {
                tokens,
                ..Default::default()
            })
        }
        Some(Value::Text(json)) if json.len() <= MAX_JSON => {
            let style = serde_json::from_str(json).map_err(|e| e.to_string())?;
            layer(&style)?;
            Ok(style)
        }
        _ => Err("Invalid saved workspace style.".into()),
    }
}

fn restore_workspace(w: &mut World, kept: &Kept, pid: Pid, style: &Style) {
    let Ok(next) = layer(style) else { return };
    kept.edits.borrow_mut().restored(pid, &style.tokens);
    if style == &Style::default() {
        kept.definitions.borrow_mut().remove(&pid);
    } else {
        kept.definitions.borrow_mut().insert(pid, style.clone());
    }
    let next = (next != theme::WorkspaceStyle::default()).then(|| Rc::new(next));
    {
        let mut layers = kept.layers.borrow_mut();
        if layers.get(&pid) == next.as_ref() {
            return;
        }
        if let Some(value) = &next {
            layers.insert(pid, value.clone());
        } else {
            layers.remove(&pid);
        }
    }
    let themes = theme::themes(w);
    if let Some(adder) = &kept.adder {
        adder.canvas(
            Some(pid),
            workspace_canvas(&themes.settings_now(), next.clone()),
        );
    }
    for (&item, space) in kept.spaces.borrow().iter() {
        if *space == pid {
            let mut item_style = themes.item(item);
            item_style.workspace = next.clone();
            themes.restore_item(w, item, item_style);
        }
    }
}

pub(crate) fn replay(poster: Option<&lince_content::jobs::Poster>, ops: &[SceneOp]) {
    let Some(poster) = poster else { return };
    let changes: Vec<_> = ops
        .iter()
        .filter(|op| match op {
            SceneOp::Setting { key, .. } => {
                matches!(
                    key.as_ref(),
                    WORKSPACE_KEY | ITEM_KEY | crate::canvas_host::METADATA
                ) || live::access_key(key)
            }
            SceneOp::Stack { .. } => true,
            _ => false,
        })
        .cloned()
        .collect();
    if changes.is_empty() {
        return;
    }
    poster.post(move |w: &mut World| {
        let Some(kept) = w.ext::<Kept>() else { return };
        let themes = theme::themes(w);
        for op in changes {
            let pid = match &op {
                SceneOp::Setting { pid, key, value } if key.as_ref() == WORKSPACE_KEY => {
                    let style = match value {
                        Some(Value::Text(text)) => serde_json::from_str(text).unwrap_or_default(),
                        _ => Style::default(),
                    };
                    restore_workspace(w, &kept, *pid, &style);
                    continue;
                }
                SceneOp::Setting { pid, .. } | SceneOp::Stack { pid, .. } => pid,
                _ => continue,
            };
            let Some(item) = kept
                .pids
                .borrow()
                .iter()
                .find_map(|(item, current)| (pid == current).then_some(*item))
            else {
                continue;
            };
            let mut style = themes.item(item);
            match op {
                SceneOp::Setting { key, value, .. }
                    if key.as_ref() == crate::canvas_host::METADATA =>
                {
                    kept.live.borrow_mut().replace(w, item, value);
                    continue;
                }
                SceneOp::Setting { key, .. } if live::access_key(&key) => {
                    kept.live.borrow_mut().forget(w, item);
                    continue;
                }
                SceneOp::Setting { value, .. } => {
                    style.own = match value {
                        Some(Value::Text(text)) => tokens_of(&text).unwrap_or_default(),
                        _ => TokenOverrides::default(),
                    };
                    style.own = kept.edits.borrow_mut().restore(item, style.own);
                }
                SceneOp::Stack { workspace, .. } => {
                    if kept.spaces.borrow_mut().insert(item, workspace) != Some(workspace) {
                        kept.live.borrow_mut().moved(w, item);
                    }
                    style.workspace = kept.layers.borrow().get(&workspace).cloned();
                }
                _ => continue,
            }
            themes.restore_item(w, item, style);
        }
    });
}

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
        workspaces: scene
            .workspaces
            .keys()
            .filter_map(|pid| {
                let style = workspace(scene, *pid).ok()?;
                (style != Style::default()).then_some((*pid, style))
            })
            .collect(),
        settings,
        gap: gap.unwrap_or(0),
        gap_set: gap.is_some(),
    }
}

fn stage_gap(adder: Option<&Adder>, gap: u16) {
    if let Some(adder) = adder {
        let job: crate::desktop_settings::StageJob =
            Box::new(move |stage: &mut dyn crate::desktop_settings::StageSide| {
                stage.take_tiling_gap(gap)
            });
        let _ = adder.desktop(job);
    }
}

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

pub fn install(w: &mut World, saved: Saved, adder: Option<Adder>) -> Rc<Kept> {
    if let Some(k) = w.ext::<Kept>() {
        return k;
    }
    let kept = Rc::new(Kept {
        edits: RefCell::default(),
        live: RefCell::default(),
        adder,
        pids: RefCell::new(BTreeMap::new()),
        spaces: RefCell::default(),
        layers: RefCell::default(),
        definitions: RefCell::default(),
    });
    w.set_ext(kept.clone());
    let themes = theme::themes(w);
    if let Some(settings) = saved.settings {
        themes.restore(w, settings);
    }
    crate::background::set(w, None, theme_canvas(&themes));
    for (pid, style) in saved.workspaces {
        restore_workspace(w, &kept, pid, &style);
    }
    outline(kept.adder.as_ref(), &themes);
    let page = customization::state(w);
    w.set(page.gap, saved.gap);
    if saved.gap_set {
        stage_gap(kept.adder.as_ref(), saved.gap);
    }
    page.set_canvas_source(Rc::new(|w: &World, stage: u8| {
        crate::workspace::pid_of_stage(w, stage).map_or_else(CanvasColours::default, |pid| {
            w.ext::<Kept>()
                .map_or_else(CanvasColours::default, |k| k.edits.borrow().colours(pid))
        })
    }));
    let k = kept.clone();
    w.on_turn_end(Rc::new(move |w: &mut World| {
        k.live.borrow_mut().prune(w, &k);
        let unsaved = themes.take_unsaved();
        let asks = page.take_asks();
        if !unsaved.theme && unsaved.items.is_empty() && asks.is_empty() {
            return;
        }
        let mut ops = Vec::new();
        if unsaved.theme {
            crate::background::set(w, None, theme_canvas(&themes));
            outline(k.adder.as_ref(), &themes);
            let profile = themes.settings_now();
            if let Some(adder) = &k.adder {
                for (&pid, layer) in k.layers.borrow().iter() {
                    adder.canvas(Some(pid), workspace_canvas(&profile, Some(layer.clone())));
                }
            }
            if let Ok(json) = serde_json::to_string(&profile) {
                ops.push(SceneOp::Setting {
                    pid: Pid::NIL,
                    key: Text::from(KEY),
                    value: Some(Value::Text(Text::from(json.as_str()))),
                });
            }
        }
        for item in unsaved.items {
            if k.pids.borrow().contains_key(&item) {
                let own = themes.item(item).own;
                let mut edits = k.edits.borrow_mut();
                k.live
                    .borrow_mut()
                    .manual(w, item, &edits.previous(item), &own);
                edits.queue(item, own);
            }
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
                        k.edits.borrow_mut().queue_canvas(pid, colours);
                    }
                }
                Ask::ResetCanvas => {
                    for pid in crate::workspace::saved_pids(w) {
                        k.edits
                            .borrow_mut()
                            .queue_canvas(pid, CanvasColours::default());
                    }
                }
            }
        }
        edits::send(w, &k);
        if let Some(adder) = k.adder.as_ref().filter(|_| !ops.is_empty()) {
            adder.record(ops);
        }
    }));
    kept
}

pub fn declared(
    w: &mut World,
    item: ItemId,
    pid: Pid,
    workspace: Pid,
    kind: &str,
    settings: &[(Text, Value)],
) {
    let Some(kept) = w.ext::<Kept>() else { return };
    let previous = kept.pids.borrow().get(&item).copied();
    if previous == Some(pid) {
        return;
    }
    if previous.is_some() {
        forget(w, &[item]);
    }
    kept.pids.borrow_mut().insert(item, pid);
    kept.spaces.borrow_mut().insert(item, workspace);
    live::declared(&kept, item, kind, settings);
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
    let own = kept.edits.borrow_mut().restore(item, own);
    let themes = theme::themes(w);
    themes.restore_item(
        w,
        item,
        ItemStyle {
            workspace: kept.layers.borrow().get(&workspace).cloned(),
            kind: style_kind(kind),
            own,
        },
    );
}

pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(kept) = w.ext::<Kept>() else { return };
    kept.pids.borrow_mut().retain(|i, _| !items.contains(i));
    kept.spaces.borrow_mut().retain(|i, _| !items.contains(i));
    for &item in items {
        kept.live.borrow_mut().forget(w, item);
    }
    kept.edits.borrow_mut().forget(items);
    theme::themes(w).forget(items);
}

fn workspace_canvas(
    profile: &ThemeSettings,
    workspace: Option<Rc<theme::WorkspaceStyle>>,
) -> crate::background::Canvas {
    let style = ItemStyle {
        workspace,
        ..Default::default()
    };
    canvas_from(|token| {
        let layer = style.workspace.as_ref()?;
        if layer.scheme.is_some() || layer.tokens.0.contains_key(&token) {
            Some(style.resolve(profile, token).0)
        } else {
            None
        }
    })
}

fn theme_canvas(themes: &theme::Themes) -> crate::background::Canvas {
    canvas_from(|token| Some(themes.authored(None, token).0))
}

fn canvas_from(resolve: impl Fn(Token) -> Option<TokenValue>) -> crate::background::Canvas {
    let colour = |token: Token| match resolve(token)? {
        TokenValue::Color([r, g, b, _]) => Some([r, g, b]),
        TokenValue::Number(_) => None,
    };
    let number = |token: Token| match resolve(token)? {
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

fn outline(adder: Option<&Adder>, themes: &theme::Themes) {
    if let (Some(adder), TokenValue::Color([r, g, b, a])) =
        (adder, themes.resolve(None, Token::Accent).0)
    {
        adder.outline(lince_content::style::rgba(r, g, b, a));
    }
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
    fn workspace_colours_migrate_to_tokens_and_resets_do_not_revive_legacy_values() {
        let mut scene = Scene::new();
        let pid = Pid::generate();
        scene.settings.insert(
            (pid, crate::background::key::BACKGROUND.into()),
            Value::Int(0xff0022),
        );
        let style = workspace(&scene, pid).unwrap();
        assert_eq!(
            style.tokens[Token::CanvasBackground.identifier()],
            "#FF0022"
        );
        let mut queue = edits::Queue::default();
        queue.restored(pid, &style.tokens);
        assert_eq!(queue.colours(pid).background, Some([255, 0, 34]));
        scene
            .settings
            .insert((pid, WORKSPACE_KEY.into()), Value::Text("{}".into()));
        assert_eq!(workspace(&scene, pid).unwrap(), Style::default());
        queue.restored(pid, &Tokens::default());
        assert_eq!(queue.colours(pid), CanvasColours::default());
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
