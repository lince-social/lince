//! A voice permission holds a single selection, made in Settings → Permissions → Allow one
//! voice action while that section is open. No binding carries a file grant, microphone,
//! recipient or reply text.
use super::*;
use crate::session::settings::parts;
use lince_content::reactive::ScopeId;
use std::time::{Duration, Instant};

struct Registry {
    panels: RefCell<BTreeMap<ItemId, Rc<Endpoint>>>,
    fresh: fn() -> String,
}

pub fn install(w: &mut World, fresh: fn() -> String) {
    w.set_ext(Rc::new(Registry {
        panels: RefCell::default(),
        fresh,
    }));
}

struct Endpoint {
    panel: Rc<Panel>,
    scope: ScopeId,
    grant: RefCell<Option<Grant>>,
    outstanding: RefCell<Vec<Active>>,
}

struct Active {
    binding: String,
    revision: u64,
    run: MutationId,
}

struct Grant {
    nonce: String,
    timer: u64,
    expires: Instant,
    state: State,
    op: Operation,
}

#[derive(PartialEq)]
struct State {
    target: (String, String),
    generation: u64,
    microphone: Option<String>,
    speaker: Option<String>,
    recipient: Option<String>,
    routing: bool,
    automatic: bool,
    muted: bool,
    reply: String,
    listener: Option<MutationId>,
}

impl State {
    fn current(p: &Panel) -> Self {
        let st = p.voice.borrow();
        Self {
            target: p.target(),
            generation: p.jobs.generation.get(),
            microphone: st.mic.clone(),
            speaker: st.speaker.clone(),
            recipient: p.recipient.borrow().clone(),
            routing: st.routing,
            automatic: st.automatic,
            muted: st.muted,
            reply: st.heard.clone(),
            listener: p.jobs.listening.get(),
        }
    }
}

fn name(op: &Operation) -> &'static str {
    match op {
        Operation::Devices => "Devices",
        Operation::EndConversation => "EndConversation",
        Operation::Check => "Check",
        Operation::Example => "Example",
        Operation::Forget => "Forget",
        Operation::SaveExamples => "SaveExamples",
        Operation::Import { path: _ } => "Import",
        Operation::Listen {
            mode: _,
            target: _,
            routing: _,
        } => "Listen",
        Operation::Read { text: _ } => "Read",
    }
}

fn ready(p: &Panel, op: &Operation) -> Result<(), String> {
    match op {
        Operation::EndConversation => {
            if p.jobs.listening.get().is_none() {
                return Err("Start a voice conversation in this view first".into());
            }
        }
        Operation::Read { text } => {
            if p.jobs.output.get().is_some() || p.voice.borrow().muted {
                return Err("Wait for playback to finish and unmute spoken replies".into());
            }
            if text.is_empty() || p.entry.reply.borrow().as_str() != text.as_str() {
                return Err("Select the latest completed reply".into());
            }
        }
        _ if p.jobs.input.get().is_some() => {
            return Err("Finish or stop the active input first".into());
        }
        _ => {}
    }
    Ok(())
}

impl Endpoint {
    fn cancel(&self, w: &mut World) {
        if let Some(grant) = self.grant.take() {
            w.cancel_timer(grant.timer);
        }
    }

    // The grant is consumed when the operation starts. Withdrawing access
    // must also stop a running operation, without touching manual playback.
    fn revoke(&self, w: &mut World) {
        self.cancel(w);
        for active in self.outstanding.take() {
            for slot in [&self.panel.jobs.input, &self.panel.jobs.output] {
                if slot.get() == Some(active.run) {
                    self.panel.stop_voice(w, slot);
                }
            }
        }
    }

    fn live(&self, w: &World) -> bool {
        let p = &self.panel;
        w.rt.scope_alive(self.scope)
            && w.peek(p.page) == Some(Page::Settings(Section::Permissions))
            && w.cell_source(p.item).is_none()
            && !w.is_inert(p.item)
            && w.items
                .get(&p.item)
                .is_some_and(|item| item.is_live() && !item.presentational)
    }

    fn reserve(self: &Rc<Self>, w: &mut World, op: Operation) -> Result<(), String> {
        self.cancel(w);
        let p = &self.panel;
        let registry = w.ext::<Registry>().ok_or("No voice behavior service")?;
        if !self.live(w)
            || !registry
                .panels
                .borrow()
                .get(&p.item)
                .is_some_and(|s| Rc::ptr_eq(s, self))
        {
            return Err("Open Allow one voice action in this Fiote Castle's Permissions".into());
        }
        ready(p, &op)?;
        let import = matches!(&op, Operation::Import { .. });
        if import && (p.entry.pick.get().is_some() || p.directory_pick.borrow().is_some()) {
            return Err("Finish the current file selection first".into());
        }
        let member = name(&op);
        let nonce = (registry.fresh)();
        let weak = Rc::downgrade(self);
        let timeout = nonce.clone();
        let timer = w.within(self.scope, |w| {
            w.after(60_000_000_000, move |w| {
                if let Some(endpoint) = weak.upgrade()
                    && endpoint
                        .grant
                        .borrow()
                        .as_ref()
                        .is_some_and(|g| g.nonce == timeout)
                {
                    endpoint.grant.take();
                    w.set(
                        endpoint.panel.voice_status,
                        "Voice permission expired".into(),
                    );
                }
            })
        });
        self.grant.replace(Some(Grant {
            nonce,
            timer,
            expires: Instant::now() + Duration::from_secs(60),
            state: State::current(p),
            op,
        }));
        if import {
            // Cancellation or expiry while the picker is open must never
            // turn its answer into an immediate, unreviewed import.
            p.pick(w, assistant::Pick::Wake(Some(timer)));
        } else {
            prepared(w, p, member);
        }
        Ok(())
    }
}

fn prepared(w: &mut World, p: &Panel, member: &str) {
    w.set(
        p.voice_status,
        format!("Allowed fiote-voice/{member} once. Review within 60 seconds.").into(),
    );
}

pub(in crate::session) fn selected(w: &mut World, p: &Rc<Panel>, ticket: u64, source: String) {
    let Some(registry) = w.ext::<Registry>() else {
        return;
    };
    let Some(slot) = registry.panels.borrow().get(&p.item).cloned() else {
        return;
    };
    let mut held = slot.grant.borrow_mut();
    let Some(grant) = held.as_mut() else { return };
    if !Rc::ptr_eq(&slot.panel, p)
        || !slot.live(w)
        || grant.timer != ticket
        || grant.expires <= Instant::now()
        || grant.state != State::current(p)
    {
        return;
    }
    if let Operation::Import { path } = &mut grant.op
        && path.is_empty()
        && source
            .strip_prefix("file:")
            .is_some_and(|key| key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        *path = source;
        drop(held);
        prepared(w, p, "Import");
    }
}

pub(in crate::session) fn mount(panel: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let Some(registry) = w.ext::<Registry>() else {
        return;
    };
    if w.cell_source(panel.item).is_some() {
        return;
    }
    let id = panel.item;
    let slot = Rc::new(Endpoint {
        panel: panel.clone(),
        scope: w.current_scope(),
        grant: RefCell::default(),
        outstanding: RefCell::default(),
    });
    if let Some(old) = registry.panels.borrow_mut().insert(id, slot.clone()) {
        old.revoke(w);
    }
    super::picks(panel, w);
    panel.sync_routing(w);
    let note = panel.voice_status;
    parts::status(w, body, "Voice permission status", note);
    caption(w, body, "Choose one action for Geist to review within 60 seconds. Listening uses the selected microphone and may send speech to the selected assistant at your provider’s rates. Playback uses the selected speaker.");
    // Every choice is a secondary button: none of them is the page's main one.
    let choices = slot.clone();
    {
        let row = parts::buttons(w, body);
        for (label, op) in [
            ("Allow one device scan", Operation::Devices),
            ("Allow one microphone check", Operation::Check),
            ("Allow one wake recording", Operation::Example),
            ("Allow saving wake examples", Operation::SaveExamples),
            ("Allow discarding wake examples", Operation::Forget),
            ("Choose one wake reference for import", Operation::Import { path: String::new() }),
            ("Allow ending this conversation", Operation::EndConversation),
            ("Allow reading the last reply aloud", Operation::Read { text: String::new() }),
            ("Allow addressed listening", listen("Addressed")),
            ("Allow wake listening", listen("Wake")),
            ("Allow local speech admission", listen("Model")),
        ] {
            let endpoint = choices.clone();
            parts::action(w, row, label, move |w| {
                let p = &endpoint.panel;
                let mut op = op.clone();
                match &mut op {
                    Operation::Read { text } => *text = p.entry.reply.borrow().clone(),
                    Operation::Listen { target, routing, .. } => {
                        *target = p.recipient.borrow().clone();
                        *routing = p.voice.borrow().routing;
                    }
                    _ => {}
                }
                if let Err(message) = endpoint.reserve(w, op) {
                    w.set(p.voice_status, message.into());
                }
            });
        }
    }
    let row = parts::buttons(w, body);
    let cancel = slot.clone();
    parts::action(w, row, "Cancel voice permission", move |w| {
        cancel.revoke(w);
        w.set(cancel.panel.voice_status, "Voice permission cleared".into());
    });
    w.on_cleanup(move |w| {
        slot.revoke(w);
        slot.panel.leave_voice(w);
        let mut map = registry.panels.borrow_mut();
        if map.get(&id).is_some_and(|s| Rc::ptr_eq(&slot, s)) {
            map.remove(&id);
        }
    });
}

fn listen(mode: &str) -> Operation {
    Operation::Listen {
        mode: mode.into(),
        target: None,
        routing: false,
    }
}

/// Return the opaque permission identity during both phases. The host
/// binds it to the complete call, verifies it on apply, and only then
/// supplies the active binding to this same synchronous dispatch.
pub fn dispatch(
    w: &mut World,
    item: ItemId,
    member: &str,
    session: bool,
    binding: Option<(&str, u64)>,
) -> Result<String, String> {
    let registry = w
        .ext::<Registry>()
        .ok_or("Voice behavior service unavailable")?;
    let slot = registry
        .panels
        .borrow()
        .get(&item)
        .cloned()
        .ok_or("Open Settings, then Permissions, then Allow one voice action")?;
    if !slot.live(w) || w.gated() || w.has_live_modal() {
        return Err("Use Allow one voice action in the open Fiote Castle on this computer".into());
    }
    let p = &slot.panel;
    let held = slot.grant.borrow();
    let grant = held
        .as_ref()
        .ok_or("Allow exactly one voice action in Settings, Permissions")?;
    if member != name(&grant.op)
        || grant.expires <= Instant::now()
        || grant.state != State::current(p)
        || matches!(&grant.op, Operation::Import { path } if path.is_empty())
    {
        return Err("The operation, private selection or voice permission changed".into());
    }
    if !session
        && matches!(
            grant.op,
            Operation::Devices
                | Operation::Check
                | Operation::Example
                | Operation::Listen { .. }
                | Operation::Read { .. }
                | Operation::EndConversation
        )
    {
        return Err("Voice devices and playback require a Park session".into());
    }
    ready(p, &grant.op)?;
    let Some((uid, revision)) = binding else {
        return Ok(grant.nonce.clone());
    };
    drop(held);
    let grant = slot.grant.take().ok_or("Voice permission withdrawn")?;
    w.cancel_timer(grant.timer);
    let run = if matches!(grant.op, Operation::EndConversation) {
        p.end_conversation(w)?
    } else {
        p.queue_voice(w, grant.op)?
    };
    let mut active = slot.outstanding.borrow_mut();
    active.retain(|a| p.jobs.scopes.borrow().contains_key(&a.run));
    if p.jobs.scopes.borrow().contains_key(&run) {
        active.push(Active {
            binding: uid.into(),
            revision,
            run,
        });
    }
    Ok(grant.nonce)
}

pub fn release(w: &mut World, uid: &str, revision: u64) -> usize {
    let Some(registry) = w.ext::<Registry>() else {
        return 0;
    };
    let panels = registry
        .panels
        .borrow()
        .values()
        .cloned()
        .collect::<Vec<_>>();
    let mut stopped = 0;
    for slot in panels {
        let p = &slot.panel;
        let mut active = slot.outstanding.borrow_mut();
        active.retain(|a| {
            if a.binding != uid || a.revision != revision {
                return true;
            }
            for job in [&p.jobs.input, &p.jobs.output] {
                if job.get() == Some(a.run) {
                    p.stop_voice(w, job);
                    stopped += 1;
                }
            }
            false
        });
    }
    stopped
}
