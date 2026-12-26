use super::{api, native_parts, uid};
use api::authoring::{AddedPart, Change, Element, Measure, PartEdit, TokenValue};
use engine::actions::Action;
use lince_content::{reactive::RtExt, vocab::ItemId, world::World};
use lince_scene::Pid;
use lince_workspace::component::{self, Command, Property};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, sync::Arc};
use tokio::{runtime::Handle, sync::oneshot};

type Backend = dyn Fn() -> Option<(Handle, Arc<engine::Engine>)>;
type Reply = oneshot::Sender<Result<Value, String>>;

struct Inspector {
    backend: Rc<Backend>,
    aliases: RefCell<BTreeMap<ItemId, (Pid, String)>>,
    history: RefCell<BTreeMap<Pid, String>>,
    applying: RefCell<BTreeMap<Pid, ItemId>>,
}

pub(crate) fn install(w: &mut World, backend: crate::scene_doc::network::Backend) {
    connect(
        w,
        Rc::new(move || Some((backend.runtime()?, backend.engine()?))),
    );
}

pub(crate) fn backend(w: &World) -> Option<(Handle, Arc<engine::Engine>)> {
    (w.ext::<Inspector>()?.backend)()
}

pub(crate) fn connect(w: &mut World, backend: Rc<Backend>) {
    w.set_ext(Rc::new(Inspector {
        backend,
        aliases: Default::default(),
        history: Default::default(),
        applying: Default::default(),
    }));
    w.set_ext(Rc::new(component::PaintInfo(|w, item, node| {
        if !matches!(
            native_parts::part_id(w, item, node)?.as_str(),
            "root" | "root/0" | "face"
        ) {
            return None;
        }
        crate::theme::live::panel(w, item)
    })));
    w.set_ext(Rc::new(component::Host {
        run: Rc::new(|w, id, command| {
            submit(w, id, command, Request::Manual, None).map_err(Arc::<str>::from)?;
            Ok("Waiting for the canvas receipt…".into())
        }),
    }));
}

impl Inspector {
    fn placement(&self, item: ItemId, pid: Pid) -> String {
        self.aliases
            .borrow()
            .get(&item)
            .filter(|(p, _)| *p == pid)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| uid("placement", pid))
    }
}

pub(crate) fn placement(w: &World, item: ItemId, pid: Pid) -> Option<String> {
    Some(w.ext::<Inspector>()?.placement(item, pid))
}

pub(crate) fn remember(w: &World, id: ItemId, new: &super::NewItem) {
    let Some(host) = w.ext::<Inspector>() else {
        return;
    };
    let mut aliases = host.aliases.borrow_mut();
    aliases.remove(&id);
    if let Some(name) = new.settings.iter().find_map(|(key, value)| match value {
        super::Value::Text(name)
            if key.as_ref() == super::SAVED_ID && nucleus::valid_uid(name, "placement") =>
        {
            Some(name.to_string())
        }
        _ => None,
    }) {
        aliases.insert(id, (new.placement.pid, name));
    }
}

pub(crate) fn forget(w: &World, ids: &[ItemId]) {
    if let Some(host) = w.ext::<Inspector>() {
        let mut aliases = host.aliases.borrow_mut();
        for id in ids {
            aliases.remove(id);
        }
    }
}

pub(crate) enum Request {
    Manual,
    Review,
    Commit {
        guard: Value,
        expires: i64,
        ticket: String,
    },
}

struct Work {
    engine: Arc<engine::Engine>,
    pid: Pid,
    placement: String,
    part: Option<(String, lince_content::rows::NodeIdx, u32)>,
    undo: Option<String>,
    command: Command,
    request: Request,
}

struct Done {
    reply: Value,
    receipt: Option<String>,
    status: &'static str,
}

fn target(
    w: &World,
    item: ItemId,
    command: &Command,
) -> Result<Option<(String, lince_content::rows::NodeIdx, u32)>, String> {
    let name = match command {
        Command::Apply { part, .. }
        | Command::Reset { part }
        | Command::Remove { part }
        | Command::Set { part, .. } => part,
        Command::Save { .. } | Command::Duplicate | Command::Undo => return Ok(None),
    };
    let parts = component::parts(w, item);
    let mut matches = parts.iter().filter(|p| &p.name == name);
    let row = matches.next().ok_or("Refresh the selected part")?;
    if matches.next().is_some() {
        return Err("Choose a uniquely named part".into());
    }
    if matches!(command, Command::Apply { .. })
        && !matches!(
            w.rows.kind[row.node as usize],
            lince_content::rows::NodeKind::Text
        )
    {
        return Err("Choose a static text part".into());
    }
    let part = native_parts::part_id(w, item, row.node).ok_or("Choose an exposed native part")?;
    Ok(Some((part, row.node, w.rows.ver[row.node as usize])))
}

pub(crate) fn submit(
    w: &mut World,
    item: ItemId,
    command: Command,
    request: Request,
    mut reply: Option<Reply>,
) -> Result<(), String> {
    let work = (|| -> Result<_, String> {
        if w.is_inert(item) || !w.items.get(&item).is_some_and(|it| it.is_live()) {
            return Err("Select a live component first".into());
        }
        let host = w.ext::<Inspector>().ok_or("No component authoring host")?;
        let (runtime, engine) = (host.backend)().ok_or("The component library is opening")?;
        let registry = w
            .ext::<crate::areas::Placed>()
            .ok_or("Missing placement registry")?;
        let pid = registry
            .pid_of(item)
            .ok_or("Save this placement before authoring")?;
        if registry.item_of(pid) != Some(item) {
            return Err("The selected component changed".into());
        }
        let placement = host.placement(item, pid);
        let part = target(w, item, &command)?;
        let undo = host.history.borrow().get(&pid).cloned();
        if matches!(command, Command::Undo) && undo.is_none() {
            return Err("No component edit to undo".into());
        }
        if host.applying.borrow().contains_key(&pid) {
            return Err("Wait for the previous edit receipt".into());
        }
        if !matches!(request, Request::Review) {
            host.applying.borrow_mut().insert(pid, item);
        }
        Ok((
            runtime,
            Work {
                engine,
                pid,
                placement,
                part,
                undo,
                command,
                request,
            },
        ))
    })();
    let (runtime, work) = match work {
        Ok(pair) => pair,
        Err(e) => {
            if let Some(reply) = reply.take() {
                let _ = reply.send(Err(e.clone()));
            }
            return Err(e);
        }
    };
    let poster = w.poster();
    runtime.spawn(async move {
        let review = matches!(work.request, Request::Review);
        let response = work.execute(reply.as_ref()).await;
        poster.post(move |w| {
            let managed = w.ext::<Inspector>();
            if !review && let Some(host) = &managed {
                host.applying.borrow_mut().remove(&work.pid);
                if let Ok(done) = &response {
                    let mut history = host.history.borrow_mut();
                    if let Some(key) = &done.receipt {
                        if history.len() >= 256 {
                            history.pop_first();
                        }
                        history.insert(work.pid, key.clone());
                    } else if matches!(work.command, Command::Undo) {
                        history.remove(&work.pid);
                    }
                }
            }
            if let Some(reply) = reply {
                let _ = reply.send(response.map(|done| done.reply));
            } else {
                let applied = response.is_ok();
                let status: Arc<str> = match response {
                    Ok(done) => done.status.into(),
                    Err(e) => e.into(),
                };
                let current = w
                    .ext::<crate::areas::Placed>()
                    .and_then(|p| p.item_of(work.pid));
                if let Some(st) = w.ext::<component::State>()
                    && let Some(target) = w.peek(st.target).flatten()
                    && (target == item || Some(target) == current)
                {
                    w.set(st.status, status);
                    if applied {
                        w.set(st.target, current);
                        let next = w.peek(st.rev).unwrap_or(0).wrapping_add(1);
                        w.set(st.rev, next);
                    }
                } else {
                    w.notices.push(status);
                }
            }
        });
    });
    Ok(())
}

fn pixels(raw: &str) -> Result<Measure, String> {
    let raw = raw.trim();
    if raw == "auto" {
        return Ok(Measure::Auto);
    }
    let value = raw
        .strip_suffix("px")
        .unwrap_or(raw)
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| (0.0..=65_536.).contains(v))
        .ok_or("Enter auto or a finite pixel length")?;
    Ok(Measure::Px(value))
}
fn token(key: &str, raw: &str) -> Result<TokenValue, String> {
    match key {
        "background" | "border" | "text" => {
            let hex = raw
                .trim()
                .strip_prefix('#')
                .ok_or("Use #RRGGBB or #RRGGBBAA")?;
            if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("Use #RRGGBB or #RRGGBBAA".into());
            }
            let mut rgba = [255; 4];
            for (n, pair) in hex.as_bytes().chunks_exact(2).enumerate() {
                rgba[n] = u8::from_str_radix(
                    std::str::from_utf8(pair).map_err(|_| "Invalid colour")?,
                    16,
                )
                .map_err(|_| "Invalid colour")?;
            }
            Ok(TokenValue::Color(rgba))
        }
        "width" | "height" | "spacing" | "padding" | "font-size" | "radius" => {
            let Measure::Px(length) = pixels(raw)? else {
                return Err("Enter a numeric token value".into());
            };
            if key == "font-size" && !(1.0..=512.).contains(&length) {
                return Err("Enter a readable font size".into());
            }
            Ok(TokenValue::Number(length))
        }
        _ => Err("Unknown native token".into()),
    }
}
fn property(edit: &mut PartEdit, property: &Property) -> Result<(), String> {
    let choices = &mut edit.style.choices;
    match property {
        Property::Row(row) => {
            choices.insert(
                "direction".into(),
                if *row { "row" } else { "column" }.into(),
            );
        }
        Property::Wrap(wrap) => {
            choices.insert("wrap".into(), if *wrap { "wrap" } else { "no-wrap" }.into());
        }
        Property::Show(show) => {
            choices.insert("display".into(), if *show { "flex" } else { "none" }.into());
        }
        Property::Dimensions { width, height } => {
            edit.style.dimensions.insert("width".into(), pixels(width)?);
            edit.style
                .dimensions
                .insert("height".into(), pixels(height)?);
        }
        Property::BindPaint { .. }
        | Property::PausePaint { .. }
        | Property::UnbindPaint { .. }
        | Property::Token { .. } => return Err("Set a token with its own patch".into()),
        Property::AddFlowGroup => return Err("Insert the group as its own part".into()),
    }
    Ok(())
}

impl Work {
    async fn canvas(&self, request: api::Request) -> Result<api::Response, String> {
        let outcome = self
            .engine
            .act(
                Action::Canvas {
                    canvas: None,
                    request,
                },
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
        serde_json::from_value(outcome.data.ok_or("Missing canvas result")?)
            .map_err(|e| e.to_string())
    }

    fn change(&self, element: &Element) -> Result<Option<api::Mutation>, String> {
        let placement = self.placement.clone();
        let current = &element.placement;
        match &self.command {
            Command::Duplicate => {
                let [x, y] = current.geometry.position;
                return Ok(Some(api::Mutation::Duplicate {
                    placement,
                    copy: uid("placement", Pid::generate()),
                    workspace: current.workspace,
                    position: [x + 24., y + 24.],
                }));
            }
            Command::Undo => {
                return Ok(Some(api::Mutation::UndoChanges {
                    receipt: self.undo.clone().ok_or("Nothing to undo")?,
                }));
            }
            Command::Save { name } => {
                api::Document::encode(name.trim().into(), current.component.clone())?;
                return Ok(None);
            }
            _ => (),
        }
        if !matches!(
            api::authoring::base(&current.component),
            api::Component::Native { .. }
        ) {
            return Err("Use the composition editor for portable parts".into());
        }
        let part = self.part.as_ref().ok_or("Choose a native part")?.0.clone();
        let mut edits = api::authoring::edits(&current.component);
        let mut edit = edits.parts.get(&part).cloned().unwrap_or_default();
        let change = match &self.command {
            Command::Apply { text, .. } => {
                if text.chars().count() > component::MAX_TEXT {
                    return Err("Part text exceeds its character limit".into());
                }
                edit.text = Some(text.clone());
                Change::SetPart { part, edit }
            }
            Command::Reset { .. } => {
                if !edits.parts.contains_key(&part) {
                    return Err("This part already uses its defaults".into());
                }
                Change::ResetPart { part }
            }
            Command::Remove { .. } => Change::RemovePart {
                part,
                cascade: false,
            },
            Command::Set {
                property: Property::AddFlowGroup,
                ..
            } => Change::InsertPart {
                part: format!("user/{}", Pid::generate().ulid()),
                definition: AddedPart {
                    parent: part,
                    component: None,
                    size: [160., 48.],
                },
            },
            Command::Set {
                property:
                    property @ (Property::BindPaint { token, .. }
                    | Property::PausePaint { token, .. }
                    | Property::UnbindPaint { token }),
                ..
            } => {
                if !matches!(part.as_str(), "root" | "root/0" | "face")
                    || !matches!(api::authoring::base(&current.component),
                    api::Component::Native { kind, .. } if matches!(kind.as_str(), "square" | "text-sand" | "editable-sand"))
                {
                    return Err("Select the root of an editable Sand.".into());
                }
                let binding = match property {
                    Property::BindPaint {
                        input,
                        choices,
                        ttl_ms,
                        ..
                    } => Some(api::style::Paint {
                        input: input.clone(),
                        choices: choices.clone(),
                        ttl_ms: *ttl_ms,
                        paused: false,
                    }),
                    Property::PausePaint { paused, .. } => {
                        let mut binding = current
                            .metadata
                            .paint
                            .get(token)
                            .cloned()
                            .ok_or("Choose a bound paint property.")?;
                        binding.paused = *paused;
                        Some(binding)
                    }
                    _ => None,
                };
                if binding.as_ref().is_some_and(|paint| !paint.valid(token)) {
                    return Err(
                        "Choose a named input, 1 to 16 opaque #RRGGBB colors and 100 to 300000 ms."
                            .into(),
                    );
                }
                return Ok(Some(api::Mutation::SetPaint {
                    workspace: current.workspace,
                    placement,
                    token: token.clone(),
                    binding,
                }));
            }
            Command::Set {
                property: Property::Token { token: key, value },
                ..
            } => {
                let key = native_parts::token_usage(key.trim());
                let part = if part == "root"
                    && matches!(key, "background" | "border")
                    && element.parts.iter().any(|p| p.id == "face")
                {
                    edit = edits.parts.get("face").cloned().unwrap_or_default();
                    "face".to_owned()
                } else {
                    part
                };
                if let Some(reference) = value
                    .as_deref()
                    .map(str::trim)
                    .and_then(lince_controls::theme::Token::from_identifier)
                {
                    native_parts::reference(key, reference)?;
                    if edit.tokens.contains_key(reference.identifier()) {
                        return Err("This name already belongs to a local token.".into());
                    }
                    edit.tokens.remove(key);
                    edit.token_uses
                        .insert(key.to_owned(), reference.identifier().to_owned());
                    Change::SetPart { part, edit }
                } else {
                    if !edit.token_uses.contains_key(key)
                        && !edit.tokens.contains_key(key)
                        && (matches!(part.as_str(), "root" | "face")
                            || (part == "root/0"
                                && (matches!(key, "SandBackground" | "SandBorder")
                                    || key == "background"
                                        && current.metadata.paint.contains_key("SandBackground")
                                    || key == "border"
                                        && current.metadata.paint.contains_key("SandBorder"))))
                        && matches!(api::authoring::base(&current.component), api::Component::Native {kind,..} if matches!(kind.as_str(), "square" | "text-sand" | "editable-sand"))
                        && let Some(key) = (match key {
                            "background" | "SandBackground" => Some("SandBackground"),
                            "border" | "SandBorder" => Some("SandBorder"),
                            "text" => Some("SandInk"),
                            _ => None,
                        })
                    {
                        let token = lince_controls::theme::Token::from_identifier(key)
                            .ok_or("Unknown Sand color.")?;
                        let value = value
                            .as_ref()
                            .map(|raw| {
                                token
                                    .parse(raw.trim())
                                    .map(|v| v.display())
                                    .ok_or("Invalid Sand color.")
                            })
                            .transpose()?;
                        return Ok(Some(api::Mutation::SetToken {
                            workspace: current.workspace,
                            placement: Some(placement),
                            theme: None,
                            token: key.into(),
                            value,
                        }));
                    }
                    Change::SetToken {
                        part,
                        token: key.into(),
                        value: value.as_ref().map(|raw| token(key, raw)).transpose()?,
                    }
                }
            }
            Command::Set { property: p, .. } => {
                property(&mut edit, p)?;
                Change::SetPart { part, edit }
            }
            _ => return Err("Choose a supported edit".into()),
        };
        change.validate()?;
        edits.apply(&change)?;
        edits.validate(&[])?;
        Ok(Some(api::Mutation::Patch {
            placement,
            changes: vec![change],
        }))
    }

    fn fresh(&self, reply: Option<&Reply>) -> Result<(), String> {
        if reply.is_some_and(|r| r.is_closed())
            || matches!(&self.request,Request::Commit{expires,..} if nucleus::execution::now().timestamp_millis()>=*expires)
        {
            return Err("Component edit expired".into());
        }
        Ok(())
    }

    async fn execute(&self, reply: Option<&Reply>) -> Result<Done, String> {
        self.fresh(reply)?;
        let api::Response::Element { element } = self
            .canvas(api::Request::InspectElement {
                placement: self.placement.clone(),
                offset: 0,
                limit: 1,
            })
            .await?
        else {
            return Err("Missing component inspection".into());
        };
        if element.placement.id != self.placement {
            return Err("The placement changed".into());
        }
        let change = self.change(&element)?;
        let revision = element.revision;
        let guard = json!(api::authoring::hash(&(
            "component/1",
            self.pid.ulid(),
            revision,
            &element.placement,
            &self.part,
            &self.command,
            &self.undo
        ))?);
        let ticket = match &self.request {
            Request::Review => {
                return Ok(Done {
                    reply: json!({"guard":guard,"review":true,"revision":revision}),
                    receipt: None,
                    status: "Reviewed.",
                });
            }
            Request::Commit {
                guard: expected,
                ticket,
                ..
            } => {
                if guard != *expected {
                    return Err("The component changed since review".into());
                }
                Some(ticket)
            }
            Request::Manual => None,
        };
        self.fresh(reply)?;
        let (outcome, receipt, status) = if let Some(mutation) = change {
            let request_id = uid("request", Pid::generate());
            let api::Response::Receipt { receipt } = self
                .canvas(api::Request::Mutate {
                    request_id: request_id.clone(),
                    expected_revision: revision,
                    mutation,
                })
                .await?
            else {
                return Err("Canvas did not return an edit receipt".into());
            };
            if receipt.request_id != request_id {
                return Err("Mismatched canvas receipt".into());
            }
            let remember = (!matches!(self.command, Command::Undo)).then_some(request_id);
            (
                json!({"applied":true,"receipt":receipt}),
                remember,
                "Component edit applied.",
            )
        } else {
            let Command::Save { name } = &self.command else {
                return Err("No component mutation".into());
            };
            let name = name.trim();
            let api::Response::Export {
                document,
                hash,
                revision: exported,
            } = self
                .canvas(api::Request::Export {
                    placement: self.placement.clone(),
                    name: name.to_string(),
                })
                .await?
            else {
                return Err("Canvas did not export this component".into());
            };
            if exported != revision || api::authoring::hash(&document)? != hash {
                return Err("The component changed during export".into());
            }
            let body = api::Document::encode(document.name, document.component)?;
            let action: Action =
                serde_json::from_str(&lince_components::organ::create_action(name, &body))
                    .map_err(|e| e.to_string())?;
            self.fresh(reply)?;
            let result = self
                .engine
                .act(action, None)
                .await
                .map_err(|e| e.to_string())?;
            let record = result.created.ok_or("Missing saved library record")?;
            (
                json!({"applied":true,"record":record,"hash":hash,"revision":exported}),
                None,
                "Saved to the component library.",
            )
        };
        Ok(Done {
            reply: json!({"ticket":ticket,"owner":"desktop","outcome":outcome}),
            receipt,
            status,
        })
    }
}
