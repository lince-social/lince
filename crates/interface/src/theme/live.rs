use super::{ItemId, Kept, Pid, Text, Token, TokenValue, Value as Setting, World, theme};
use crate::canvas_host::METADATA;
use nucleus::{
    canvas::{Metadata, style::Paint},
    geist::{Call, Revision},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

type Key = (ItemId, Token);
type Row = (lince_content::rows::NodeIdx, u32);
type Generation = (Row, Option<Row>);
type Sources = BTreeMap<String, Paint>;

struct Lease {
    owner: Revision,
    ticket: String,
    generation: Generation,
    timer: Option<u64>,
}

#[derive(Default)]
pub(super) struct Live {
    sources: BTreeMap<ItemId, Sources>,
    epochs: BTreeMap<Key, Pid>,
    leases: BTreeMap<Key, Lease>,
}

pub(crate) fn supported(kind: &str) -> bool {
    matches!(
        kind,
        crate::sands::SQUARE | crate::sands::TEXT | crate::sands::EDITABLE
    )
}

fn declarations(json: &str) -> Option<Sources> {
    let metadata: Metadata = serde_json::from_str(json).ok()?;
    metadata
        .paint
        .iter()
        .all(|(token, p)| p.valid(token))
        .then_some(metadata.paint)
}

pub(crate) fn bound(w: &World, item: ItemId) -> bool {
    w.ext::<Kept>().is_some_and(|k| {
        k.live
            .borrow()
            .sources
            .get(&item)
            .is_some_and(|m| !m.is_empty())
    })
}

pub(crate) fn private(json: &str) -> bool {
    declarations(json).is_none_or(|sources| !sources.is_empty())
}

pub(super) fn access_key(key: &str) -> bool {
    matches!(key, "backend.area" | crate::practice::KEY)
}

pub(super) fn declared(kept: &Kept, item: ItemId, kind: &str, settings: &[(Text, Setting)]) {
    if !supported(kind) || settings.iter().any(|(k, _)| access_key(k)) {
        return;
    }
    let sources = settings
        .iter()
        .find_map(|(k, v)| match v {
            Setting::Text(json) if k.as_ref() == METADATA => declarations(json),
            _ => None,
        })
        .unwrap_or_default();
    let mut live = kept.live.borrow_mut();
    for token in sources
        .keys()
        .filter_map(|name| Token::from_identifier(name))
    {
        live.epochs.insert((item, token), Pid::generate());
    }
    live.sources.insert(item, sources);
}

impl Live {
    fn stop(&mut self, w: &mut World, key: Key) {
        if let Some(lease) = self.leases.remove(&key) {
            if let Some(timer) = lease.timer {
                w.cancel_timer(timer);
            }
            theme::themes(w).paint(w, key.0, key.1, None);
        }
        if let Some(epoch) = self.epochs.get_mut(&key) {
            *epoch = Pid::generate();
        }
    }

    pub(super) fn moved(&mut self, w: &mut World, item: ItemId) {
        for token in [Token::SandBackground, Token::SandBorder] {
            self.stop(w, (item, token));
        }
    }

    pub(super) fn forget(&mut self, w: &mut World, item: ItemId) {
        self.moved(w, item);
        self.sources.remove(&item);
        self.epochs.retain(|&(id, _), _| id != item);
    }

    pub(super) fn replace(&mut self, w: &mut World, item: ItemId, value: Option<Setting>) {
        let Some(old) = self.sources.get(&item) else {
            return;
        };
        let next = match value {
            Some(Setting::Text(json)) => declarations(&json).unwrap_or_default(),
            _ => Sources::default(),
        };
        if old == &next {
            return;
        }
        for token in [Token::SandBackground, Token::SandBorder] {
            let key = (item, token);
            let name = token.identifier();
            if self.sources[&item].get(name) == next.get(name) {
                continue;
            }
            self.stop(w, key);
            if next.contains_key(name) {
                self.epochs.insert(key, Pid::generate());
            } else {
                self.epochs.remove(&key);
            }
        }
        self.sources.insert(item, next);
    }

    pub(super) fn manual(
        &mut self,
        w: &mut World,
        item: ItemId,
        previous: &super::TokenOverrides,
        authored: &super::TokenOverrides,
    ) {
        for token in [Token::SandBackground, Token::SandBorder] {
            if previous.0.get(&token) != authored.0.get(&token)
                && let Some(paint) = self
                    .sources
                    .get_mut(&item)
                    .and_then(|m| m.get_mut(token.identifier()))
            {
                paint.paused = true;
                self.stop(w, (item, token));
            }
        }
    }

    pub(super) fn prune(&mut self, w: &mut World, kept: &Kept) {
        if self.leases.is_empty() {
            return;
        }
        let stale = self
            .leases
            .iter()
            .filter_map(|(&key, lease)| {
                (mounted(w, kept, key.0).map(|(_, generation)| generation)
                    != Some(lease.generation))
                .then_some(key)
            })
            .collect::<Vec<_>>();
        for key in stale {
            self.stop(w, key)
        }
    }
}

pub(super) fn by_pid(w: &World, kept: &Kept, pid: Pid) -> Option<ItemId> {
    let placed = w.ext::<crate::areas::Placed>()?;
    let item = placed.item_of(pid)?;
    (placed.pid_of(item) == Some(pid) && kept.pids.borrow().get(&item) == Some(&pid))
        .then_some(item)
}

pub(super) fn editable(w: &World, kept: &Kept, item: ItemId) -> Option<Pid> {
    kept.live.borrow().sources.get(&item)?;
    Some(mounted(w, kept, item)?.0)
}

fn mounted(w: &World, kept: &Kept, item: ItemId) -> Option<(Pid, Generation)> {
    let row = w.items.get(&item)?;
    let workspace = kept.spaces.borrow().get(&item).copied()?;
    let placed = w.ext::<crate::areas::Placed>()?;
    let pid = kept.pids.borrow().get(&item).copied()?;
    if w.gated()
        || w.is_inert(item)
        || w.cell_source(item).is_some()
        || !row.is_live()
        || !w.rows.is_live(row.root)
        || w.private_control_root(row.root, None)
        || placed.pid_of(item) != Some(pid)
        || placed.item_of(pid) != Some(item)
        || crate::workspace::active(w) != Some(workspace)
    {
        return None;
    }
    let face = crate::canvas_host::native_parts::face_node(w, row.root)
        .ok()?
        .map(|node| (node, w.rows.ver[node as usize]));
    Some((workspace, ((row.root, w.rows.ver[row.root as usize]), face)))
}

pub(crate) fn release(w: &mut World, owner: Option<&Revision>) -> usize {
    let Some(kept) = w.ext::<Kept>() else {
        return 0;
    };
    let mut live = kept.live.borrow_mut();
    let revoke: Vec<_> = live
        .leases
        .iter()
        .filter_map(|(&key, l)| owner.is_none_or(|r| *r == l.owner).then_some(key))
        .collect();
    for key in &revoke {
        live.stop(w, *key);
    }
    revoke.len()
}

pub(crate) fn panel(w: &World, item: ItemId) -> Option<Vec<String>> {
    let kept = w.ext::<Kept>()?;
    mounted(w, &kept, item)?;
    let live = kept.live.borrow();
    let themes = w.ext::<theme::Themes>()?;
    let mut lines = Vec::new();
    for (name, paint) in live.sources.get(&item)? {
        let token = Token::from_identifier(name)?;
        let status = if paint.paused {
            "paused"
        } else if live.leases.contains_key(&(item, token)) {
            "approved"
        } else {
            "waiting for approval"
        };
        let (fallback, source) = themes.authored(Some(item), token);
        let (effective, winning) = themes.resolve(Some(item), token);
        lines.push(format!(
            "{name} · {} · {status} · {} ms\n{}\n{} from {winning} · fallback {} from {source}",
            paint.input,
            paint.ttl_ms,
            paint.choices.join(", "),
            effective.display(),
            fallback.display()
        ));
    }
    Some(lines)
}

pub(crate) fn discover(w: &World, item: ItemId) -> Value {
    let Some(kept) = w.ext::<Kept>() else {
        return Value::Null;
    };
    let Some((workspace, _)) = mounted(w, &kept, item) else {
        return Value::Null;
    };
    let live = kept.live.borrow();
    let Some(sources) = live.sources.get(&item).filter(|m| !m.is_empty()) else {
        return Value::Null;
    };
    json!({"workspace":workspace.ulid(),"properties":sources})
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
enum Operation {
    Paint {
        workspace: String,
        input: String,
        value: Value,
    },
    Profile {
        scheme: String,
    },
    ProfileToken {
        kind: Option<String>,
        token: String,
        value: Value,
    },
}

pub(crate) fn describe() -> Value {
    json!({
        "appearance":schemars::schema_for!(Operation),
        "appearance_address":"For paint, choose the placement UID from item, one token in part, and its fixed workspace and input from item.paint. Use a listed color or null to clear the output. Approval pins this behavior revision until release. Pause or unbind in Live paint to stop. Profile needs an independent local decision with empty subject and part.",
        "profile_schemes":theme::ColorScheme::ALL,
        "profile_kinds":theme::SandStyleKind::ALL,
        "appearance_read":schemars::schema_for!(super::inspect::Target),
        "appearance_inspection":"Read appearance with one token in part and a scope in args. Use an empty subject for profile, the workspace UID for workspace or theme, or a Sand UID for placement or face. For workspace, supply kind to check the inherited value for a specific Sand type. For face, inspect SandBackground or SandBorder. Profile-token writes require a separate local decision. Supply a string or null to reset.",
    })
}

struct Delivery<'a> {
    owner: &'a Revision,
    ticket: &'a str,
    expires_at_ms: i64,
}

pub(crate) fn handles(member: &str) -> bool {
    matches!(
        member,
        "appearance/profile" | "appearance/profile-token" | "appearance/paint"
    )
}

pub(crate) fn check(w: &mut World, call: &Call) -> Result<Value, String> {
    invoke(w, call, None)
}

pub(crate) fn apply(
    w: &mut World,
    call: &Call,
    owner: &Revision,
    ticket: &str,
    expires_at_ms: i64,
) -> Result<Value, String> {
    invoke(
        w,
        call,
        Some(Delivery {
            owner,
            ticket,
            expires_at_ms,
        }),
    )
}

fn invoke(w: &mut World, call: &Call, delivery: Option<Delivery<'_>>) -> Result<Value, String> {
    if w.gated()
        || w.has_live_modal()
        || w.pressed.is_some()
        || call.owner != "desktop"
        || call.version != 1
    {
        return Err("Use the unlocked desktop after manual input.".into());
    }
    let kept = w
        .ext::<Kept>()
        .ok_or("The local theme owner is unavailable.")?;
    let (_, name) = call
        .member
        .split_once('/')
        .ok_or("Select an appearance operation.")?;
    let mut args = call.args.clone();
    if args
        .as_object_mut()
        .ok_or("Supply named appearance fields.")?
        .insert("op".into(), json!(name))
        .is_some()
    {
        return Err("The appearance operation must be fixed.".into());
    }
    let operation: Operation =
        serde_json::from_value(args).map_err(|_| "Invalid appearance fields.")?;
    match operation {
        Operation::ProfileToken { kind, token, value } => super::inspect::edit_profile(
            w,
            call,
            kind.as_deref(),
            &token,
            &value,
            delivery.is_some(),
        ),
        Operation::Profile { scheme } => {
            if !call.subject.is_empty() || !call.part.is_empty() || kept.adder.is_none() {
                return Err("Profile changes require the local settings owner.".into());
            }
            let scheme: theme::ColorScheme = serde_json::from_value(json!(scheme))
                .map_err(|_| "Choose a bundled profile scheme.")?;
            let themes = theme::themes(w);
            let previous = themes.settings_now();
            if delivery.is_none() {
                return Ok(
                    json!({"review":true,"guard":{"authority":"local-profile","before":previous.scheme,"scheme":scheme,"schemes":theme::ColorScheme::ALL}}),
                );
            }
            if previous.scheme != scheme && !themes.update(w, |s| s.scheme = scheme) {
                return Err("Could not apply the profile scheme.".into());
            }
            Ok(json!({"profile":scheme,"changed":previous.scheme!=scheme}))
        }
        Operation::Paint {
            workspace,
            input,
            value,
        } => {
            let pid = Pid::from_ulid(&call.subject).ok_or("Choose a stable Sand placement.")?;
            let item = by_pid(w, &kept, pid).ok_or("Placement unavailable.")?;
            let [name] = &call.part[..] else {
                return Err("Choose a single exposed paint property.".into());
            };
            let token = Token::from_identifier(name).ok_or("Unknown paint token.")?;
            let key = (item, token);
            let Some((space, generation)) = mounted(w, &kept, item) else {
                kept.live.borrow_mut().moved(w, item);
                return Err("Select a mounted Sand on the current workspace.".into());
            };
            let mut live = kept.live.borrow_mut();
            let paint = live
                .sources
                .get(&item)
                .and_then(|sources| sources.get(name))
                .ok_or("Declare this color input in Live paint first.")?;
            if workspace != space.ulid() || input != paint.input || paint.paused {
                return Err("The workspace, input or pause state changed.".into());
            }
            let color = color(paint, token, &value)?;
            let ttl_ms = paint.ttl_ms;
            let lease = live.leases.get(&key);
            if lease.is_some_and(|l| l.generation != generation) {
                live.stop(w, key);
                return Err("The live Sand was replaced.".into());
            }
            if let Some(delivery) = delivery {
                if lease.is_some_and(|l| &l.owner != delivery.owner) {
                    return Err(
                        "Release the previous binding revision before authorizing another.".into(),
                    );
                }
                if lease.is_some_and(|l| l.ticket == delivery.ticket) {
                    return Ok(json!({"duplicate":true}));
                }
                return live.deliver(w, key, delivery, generation, ttl_ms, color);
            }
            let epoch = live.epochs.get(&key).ok_or("Stale paint declaration.")?;
            Ok(json!({"review":lease.is_none(),"guard":{
                "workspace":workspace,"placement":call.subject,"part":name,"paint":paint,"value":value,
                "mount":generation,"epoch":epoch.ulid()}}))
        }
    }
}

fn color(paint: &Paint, token: Token, value: &Value) -> Result<Option<TokenValue>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let selected = value
        .as_str()
        .filter(|v| paint.choices.iter().any(|s| s == v))
        .ok_or("Choose one of this property's approved colors.")?;
    token
        .parse(selected)
        .filter(|c| matches!(c, TokenValue::Color([_, _, _, 255])))
        .map(Some)
        .ok_or("Choose an opaque color.".into())
}

impl Live {
    fn deliver(
        &mut self,
        w: &mut World,
        key: Key,
        delivery: Delivery<'_>,
        generation: Generation,
        ttl_ms: u32,
        color: Option<TokenValue>,
    ) -> Result<Value, String> {
        let remaining = delivery
            .expires_at_ms
            .saturating_sub(nucleus::execution::now().timestamp_millis());
        let duration_ms = remaining.min(i64::from(ttl_ms));
        if duration_ms <= 0 {
            return Err("This paint decision expired.".into());
        }
        if !theme::themes(w).paint(w, key.0, key.1, color) {
            return Err("The paint target is unavailable.".into());
        }
        if let Some(timer) = self.leases.get(&key).and_then(|l| l.timer) {
            w.cancel_timer(timer);
        }
        let timer = color.map(|_| {
            let ticket = delivery.ticket.to_owned();
            w.after(duration_ms as u64 * 1_000_000, move |w| {
                let Some(kept) = w.ext::<Kept>() else { return };
                if let Some(lease) = kept.live.borrow_mut().leases.get_mut(&key)
                    && lease.ticket == ticket
                {
                    lease.timer = None;
                    theme::themes(w).paint(w, key.0, key.1, None);
                }
            })
        });
        self.epochs.insert(key, Pid::generate());
        self.leases.insert(
            key,
            Lease {
                owner: delivery.owner.clone(),
                ticket: delivery.ticket.to_owned(),
                generation,
                timer,
            },
        );
        Ok(json!({"paint":key.1.identifier(),"active":color.is_some(),"duration_ms":duration_ms}))
    }
}
