use super::*;
use nucleus::geist::Call;
use serde_json::{Value as Json, json};

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "scope", rename_all = "kebab-case", deny_unknown_fields)]
pub(super) enum Target {
    Profile { kind: Option<String> },
    Workspace { kind: Option<String> },
    Theme { name: String },
    Placement,
    Face,
}

fn parse_kind(name: Option<&str>, token: Token) -> Result<Option<SandStyleKind>, String> {
    if let Some(name) = name {
        if token.is_canvas() {
            return Err("Canvas tokens apply to a workspace or the whole profile.".into());
        }
        Ok(Some(
            serde_json::from_value(json!(name)).map_err(|_| "Choose an exposed Sand type.")?,
        ))
    } else {
        Ok(None)
    }
}

fn values(profile: &ThemeSettings, kind: Option<SandStyleKind>) -> Option<&TokenOverrides> {
    match kind {
        Some(k) => profile.kinds.get(&k),
        None => Some(&profile.global),
    }
}

fn assign(
    profile: &mut ThemeSettings,
    kind: Option<SandStyleKind>,
    token: Token,
    value: Option<TokenValue>,
) {
    let values = match kind {
        Some(kind) => profile.kinds.entry(kind).or_default(),
        None => &mut profile.global,
    };
    if let Some(value) = value {
        values.set(token, value);
    } else {
        values.0.remove(&token);
        if values.0.is_empty()
            && let Some(kind) = kind
        {
            profile.kinds.remove(&kind);
        }
    }
}

fn consumers(
    w: &World,
    kept: &Kept,
    token: Token,
    themes: &theme::Themes,
    profile: &ThemeSettings,
    matches: impl Fn(ItemId, Pid, &ItemStyle, &'static str) -> bool,
) -> Vec<String> {
    if token.is_canvas() {
        return vec![];
    }
    let mut ids = Vec::new();
    for (&item, &pid) in kept.pids.borrow().iter() {
        let Some(workspace) = live::editable(w, kept, item) else {
            continue;
        };
        let style = themes.item(item);
        let (_, source) = style.resolve(profile, token);
        if matches(item, workspace, &style, source) {
            ids.push(pid.ulid());
        }
    }
    ids.sort();
    ids
}

fn profile_consumers(
    w: &World,
    kept: &Kept,
    token: Token,
    kind: Option<SandStyleKind>,
    themes: &theme::Themes,
    profile: &ThemeSettings,
) -> Vec<String> {
    consumers(w, kept, token, themes, profile, |_, _, style, source| {
        !matches!(source, "Workspace" | "This Sand")
            && match kind {
                Some(k) => style.kind == Some(k),
                None => source != "Sand type",
            }
    })
}

fn report(
    value: Option<TokenValue>,
    effective: (TokenValue, &str),
    reset: (TokenValue, &str),
    ids: &[String],
) -> Json {
    json!({"authored":value.map(|v|v.display()),"effective":effective.0.display(),"source":effective.1,
        "reset":{"value":reset.0.display(),"source":reset.1},
        "consumers":ids.iter().take(256).collect::<Vec<_>>(),"consumer_count":ids.len(),
        "consumer_scope":"Mounted editable Sands in the active workspace"})
}

pub(crate) fn read(w: &World, call: &Call) -> Result<Json, String> {
    if call.version != 1 || call.owner != "desktop" || w.gated() || w.has_live_modal() {
        return Err("Inspect the unlocked desktop.".into());
    }
    let [key] = call.part.as_slice() else {
        return Err("Choose one token in part.".into());
    };
    let token = Token::from_identifier(key).ok_or("Unknown appearance token.")?;
    let target: Target =
        serde_json::from_value(call.args.clone()).map_err(|_| "Choose a token scope.")?;
    let kept = w.ext::<Kept>().ok_or("No local appearance owner.")?;
    let themes = w
        .ext::<theme::Themes>()
        .ok_or("Appearance is still loading.")?;
    let profile = themes.settings_now();
    let subject = || Pid::from_ulid(&call.subject).ok_or("Choose a stable subject UID.");
    match target {
        Target::Profile { kind } => {
            if !call.subject.is_empty() {
                return Err("A profile token has no workspace or placement subject.".into());
            }
            let kind = parse_kind(kind.as_deref(), token)?;
            let style = ItemStyle {
                kind,
                ..Default::default()
            };
            let mut reset = profile.clone();
            assign(&mut reset, kind, token, None);
            let ids = profile_consumers(w, &kept, token, kind, &themes, &profile);
            Ok(report(
                values(&profile, kind)
                    .and_then(|v| v.0.get(&token))
                    .copied(),
                style.resolve(&profile, token),
                style.resolve(&reset, token),
                &ids,
            ))
        }
        Target::Face => {
            use crate::canvas_host::native_parts::{FacePaint, face_paint};
            let item = live::by_pid(w, &kept, subject()?).ok_or("Choose a mounted placement.")?;
            live::editable(w, &kept, item).ok_or("This Sand cannot be inspected.")?;
            let reset = themes.authored(Some(item), token);
            let ids = std::slice::from_ref(&call.subject);
            let mut result = match face_paint(w, item, token)? {
                FacePaint::Inherit => {
                    let mut result = report(None, reset, reset, ids);
                    if themes.resolve(Some(item), token).1 == "Live binding" {
                        result["fallback"] = result["effective"].take();
                        result["source"] = json!("Live binding");
                    }
                    result
                }
                FacePaint::Literal(rgba) => {
                    let value = TokenValue::Color(rgba);
                    report(Some(value), (value, "Part"), reset, ids)
                }
                FacePaint::Reference(reference) => {
                    let actual = themes.authored(Some(item), reference);
                    let mut result = report(None, actual, reset, ids);
                    result["authored"] = json!(reference.identifier());
                    result
                }
            };
            result["part"] = json!("face");
            Ok(result)
        }
        Target::Placement => {
            if token.is_canvas() {
                return Err("A Sand cannot own a canvas token.".into());
            }
            let item = live::by_pid(w, &kept, subject()?).ok_or("Choose a mounted placement.")?;
            live::editable(w, &kept, item).ok_or("This Sand cannot be inspected.")?;
            let mut style = themes.item(item);
            let actual = style.resolve(&profile, token);
            let authored = style.own.0.remove(&token);
            let mut result = report(
                authored,
                actual,
                style.resolve(&profile, token),
                std::slice::from_ref(&call.subject),
            );
            if themes.resolve(Some(item), token).1 == "Live binding" {
                result["fallback"] = result["effective"].take();
                result["source"] = json!("Live binding");
            }
            Ok(result)
        }
        scope => {
            let ws = subject()?;
            if Some(ws) != crate::workspace::active(w) {
                return Err("Open the requested workspace before inspecting it.".into());
            }
            let style = kept
                .definitions
                .borrow()
                .get(&ws)
                .cloned()
                .unwrap_or_default();
            if let Target::Theme { name } = scope {
                let preset = style.themes.get(&name).ok_or("Choose a workspace theme.")?;
                let selected = style.theme.as_ref() == Some(&name);
                let scheme = serde_json::from_value(json!(preset.scheme))
                    .map_err(|_| "Invalid theme scheme.")?;
                let base = ThemeSettings {
                    scheme,
                    ..Default::default()
                };
                let fallback = base.resolve(token, None, &TokenOverrides::default());
                let value = overrides(&preset.tokens)?.0.get(&token).copied();
                let ids = if selected {
                    consumers(w, &kept, token, &themes, &profile, |_, space, _, source| {
                        space == ws && matches!(source, "Workspace theme" | "Workspace scheme")
                    })
                } else {
                    vec![]
                };
                let mut result = report(
                    value,
                    value.map_or(fallback, |v| (v, "Workspace theme")),
                    fallback,
                    &ids,
                );
                result["active"] = json!(selected);
                return Ok(result);
            }
            let Target::Workspace { kind } = scope else {
                return Err("Choose a workspace token.".into());
            };
            let kind = parse_kind(kind.as_deref(), token)?;
            let mut workspace = layer(&style)?;
            let actual = ItemStyle {
                kind,
                workspace: Some(Rc::new(workspace.clone())),
                ..Default::default()
            };
            let value = workspace.tokens.0.remove(&token);
            let reset = ItemStyle {
                kind,
                workspace: Some(Rc::new(workspace)),
                ..Default::default()
            };
            let ids = consumers(
                w,
                &kept,
                token,
                &themes,
                &profile,
                |_, space, style, source| {
                    space == ws
                        && source != "This Sand"
                        && kind.is_none_or(|k| style.kind == Some(k))
                },
            );
            Ok(report(
                value,
                actual.resolve(&profile, token),
                reset.resolve(&profile, token),
                &ids,
            ))
        }
    }
}

pub(super) fn edit_profile(
    w: &mut World,
    call: &Call,
    kind: Option<&str>,
    name: &str,
    raw: &Json,
    apply: bool,
) -> Result<Json, String> {
    let kept = w.ext::<Kept>().ok_or("No local appearance owner.")?;
    if kept.adder.is_none() || !call.subject.is_empty() || !call.part.is_empty() {
        return Err("Only the local profile owner can edit its overrides.".into());
    }
    let token = Token::from_identifier(name).ok_or("Unknown profile token.")?;
    let kind = parse_kind(kind, token)?;
    let value = if raw.is_null() {
        None
    } else {
        Some(
            raw.as_str()
                .and_then(|text| token.parse(text))
                .filter(|v| !matches!(v,TokenValue::Color([_,_,_,a]) if *a!=255))
                .ok_or("Supply an opaque color, a number in range, or null to reset.")?,
        )
    };
    let themes = theme::themes(w);
    let profile = themes.settings_now();
    let mut next = profile.clone();
    assign(&mut next, kind, token, value);
    if !apply {
        let ids = profile_consumers(w, &kept, token, kind, &themes, &profile);
        let stamp = nucleus::json::sha256_hex(&(&profile, &ids)).map_err(|e| e.to_string())?;
        let style = ItemStyle {
            kind,
            ..Default::default()
        };
        return Ok(
            json!({"review":true,"guard":{"authority":"local-profile-token","token":name,"kind":kind,
            "before":style.resolve(&profile,token).0.display(),"after":style.resolve(&next,token).0.display(),
            "value":value.map(|v|v.display()),"mounted_consumers":ids.len(),"stamp":stamp}}),
        );
    }
    let changed = profile != next;
    if changed && !themes.set(w, next) {
        return Err("The profile override is invalid.".into());
    }
    Ok(json!({"token":name,"kind":kind,"changed":changed,"reset":value.is_none()}))
}
