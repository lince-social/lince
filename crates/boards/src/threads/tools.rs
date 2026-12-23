//! The message tools (T45–T55, T63–T68): "+" opens a panel above the composer, built only while
//! open, closed by "+", by Escape in the composer (the keyboard goes to "+") or when the keyboard
//! leaves the composer and the panel. It attaches files through the interface's picker, adds
//! references, a step list and a question to the draft, lists the attached items, offers the
//! commands and the literal-text switch. A private conversation offers attaching only (T54).
//!
//! "Paste image" (T49) attaches the clipboard's picture, read by the Stage (`World::paste_as`), as
//! "pasted-image.png". Dictation (T55) is the speech component's part, hosted here when the Program
//! installed it (`lince_component_hosts::Dictation`).
//!
//! Not here (DECISIONS B-35): referencing a local file (the picker never names a path, `05u`
//! #40) and an agent's own commands (the Fiote's catalogue is not a query yet).

use super::composer::save;
use super::parts::{self, Part};
use super::{Pick, St};
use crate::kit;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{FileMode, FileScope};
use lince_content::world::{FieldBinding, ShellEvent, World};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The built-in commands (T63): (name, target, description, inserted). `/login` is still taken
/// as `/connect`.
const COMMANDS: [(&str, &str, &str, &str); 2] = [
    ("connect", "Lince", "Connect a provider", "/connect"),
    (
        "stop-all",
        "Lince",
        "Stop every Fiote reply and outside access",
        "/stop-all",
    ),
];
const FIELD_TYPES: [&str; 5] = [
    "Text",
    "Number",
    "Yes / no",
    "One choice",
    "Several choices",
];
/// Fields a question holds (T68).
const MAX_QUESTION_FIELDS: usize = 32;

/// The question being written (T68): its fields as (label, type, choices, required).
#[derive(Clone, Default, PartialEq)]
struct QuestionDraft {
    fields: Vec<(String, String, Vec<String>, bool)>,
}

/// The panel under `col`, shown while the composer's tools are open.
pub(super) fn panel(w: &mut World, col: NodeIdx, st: &Rc<St>) {
    let slot = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let commands = st.agent_commands;
    w.on_cleanup(move |w| w.set(commands, false));
    let question_open = w.signal(false);
    let kind = w.signal(0usize);
    let question = w.signal(QuestionDraft::default());
    let s = st.clone();
    w.effect(move |w| {
        if !w.get(s.composer.tools) {
            return;
        }
        let private = w.read(s.private);
        let p = w.node(
            slot,
            NodeKind::Scroll,
            LayoutStyle {
                max: [f32::INFINITY, 300.0],
                ..LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .pad(8.0)
                    .gap(8.0)
                    .scroll_y()
            },
            Visual {
                fill: kit::BACKGROUND,
                border: 1.0,
                border_colour: kit::ACCENT,
                radius: 6.0,
                shadow: None,
            },
        );
        // In Fiote's thread the panel is named as its +, "Add to message".
        let name = if s.single {
            super::composer::single::ADD
        } else {
            "Message tools"
        };
        w.semantics(
            p,
            Semantics {
                role: Role::Group,
                name: Some(name.into()),
                ..Default::default()
            },
        );
        let r = kit::row(w, p, 8.0);
        let s2 = s.clone();
        kit::button(w, r, "Attach files", move |w| attach(w, &s2));
        let (s3, paste) = (
            s.clone(),
            Rc::new(std::cell::Cell::new(lince_content::rows::NIL)),
        );
        let asked_from = paste.clone();
        paste.set(kit::button(w, r, "Paste image", move |w| {
            paste_image(w, &s3, asked_from.get())
        }));
        if !private {
            reference(w, p, &s);
            step_list(w, p, &s);
            question_form(w, p, &s, question_open, kind, question);
        }
        if let Some(host) = w.ext::<lince_component_hosts::Dictation>() {
            let st = s.clone();
            let thread = w.get(st.shown);
            (host.0)(
                w,
                st.item,
                p,
                Rc::new(move |w, transcript| {
                    if thread.is_none() || w.peek(st.shown) != Some(thread) {
                        return Err("This draft has changed".into());
                    }
                    if w.peek(st.sending)
                        .unwrap_or_default()
                        .iter()
                        .any(|m| Some(m.thread) == thread)
                    {
                        return Err("Wait for the message to finish sending".into());
                    }
                    let field = st.composer.field.get();
                    let original = w.field_text(field).ok_or("The draft is closed")?;
                    let separator =
                        if original.is_empty() || original.ends_with(char::is_whitespace) {
                            ""
                        } else {
                            " "
                        };
                    let combined = format!("{original}{separator}{transcript}");
                    if combined.len() > super::drafts::MAX_TEXT {
                        return Err(super::drafts::TOO_LONG.into());
                    }
                    kit::set_field_text(w, field, &combined);
                    Ok(())
                }),
            );
        }
        if let Some(agent) = w.untrack(|w| w.peek(s.agent).flatten()) {
            agent.tools(w, p);
        }
        if !s.single {
            attached(w, p, &s);
        }
        if !private {
            command_list(w, p, &s, commands);
            let s3 = s.clone();
            kit::bound_button(
                w,
                p,
                "Literal text",
                move |w| {
                    if w.get(s3.composer.literal) {
                        Arc::from("Literal text: on")
                    } else {
                        Arc::from("Literal text: off")
                    }
                },
                {
                    let s4 = s.clone();
                    move |w| {
                        let on = w.peek(s4.composer.literal).unwrap_or(false);
                        w.set(s4.composer.literal, !on);
                    }
                },
            );
        }
    });
    let s = st.clone();
    w.effect(move |w| {
        let Some(focus) = w.focus_tracked() else {
            return;
        };
        if !w.untrack(|w| w.peek(s.composer.tools).unwrap_or(false)) {
            return;
        }
        let inside = |w: &World, mut n: NodeIdx| loop {
            if n == slot || n == s.composer.field.get() || n == s.composer.tools_button.get() {
                return true;
            }
            match w.rows.parent.get(n as usize).copied() {
                Some(p) if p != n && p != lince_content::rows::NIL => n = p,
                _ => return false,
            }
        };
        if w.rows.is_live(focus) && !inside(w, focus) {
            w.untrack(|w| w.set(s.composer.tools, false));
        }
    });
    // Opening the file picker closes the tools. Keep pending attachments
    // and their Remove controls visible alongside the Fiote draft.
    if st.single {
        let parts = st.composer.parts;
        let present = w.memo(move |w| w.with(parts, |items| !items.is_empty()));
        let s = st.clone();
        w.effect(move |w| {
            if w.read(present) {
                let list = w.node(
                    slot,
                    NodeKind::Scroll,
                    LayoutStyle {
                        max: [f32::INFINITY, 120.0],
                        ..LayoutStyle::column().w(Sizing::Fill(1.0)).scroll_y()
                    },
                    Visual::NONE,
                );
                attached(w, list, &s);
            }
        });
    }
    files(w, st);
}

/// "Attach files" (T47): the interface's picker; the granted files are read, then attached. A
/// picker that cannot open is refused in the next turn (`FileRefused`), shown in the status line.
fn attach(w: &mut World, st: &Rc<St>) {
    *st.pick.borrow_mut() = Some(Pick::Attach);
    w.pick_file(st.item, FileMode::Read, FileScope::File, false);
}

/// What the picker granted the section: files to attach, read and attached at most 4 MiB in all
/// (T47), or the new file an attachment is saved to (T72); a refusal shows where it was asked.
fn files(w: &mut World, st: &Rc<St>) {
    let s = st.clone();
    w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
        ShellEvent::FileGranted { item, grants } if *item == s.item => {
            match s.pick.borrow_mut().take() {
                Some(Pick::Attach) => {
                    let mut loading = w.peek(s.composer.loading).unwrap_or_default();
                    for g in grants {
                        let id = w.fetch(&g.source, parts::MAX_BYTES as u64 + 1);
                        loading.push((id, Arc::from(&*g.name)));
                    }
                    w.set(s.composer.loading, loading);
                }
                Some(Pick::Save { fetch, status }) => {
                    if let Some(g) = grants.first() {
                        super::message::write_attachment(w, fetch, &g.source, status);
                    }
                }
                None => {}
            }
        }
        ShellEvent::FileRefused { item, reason } if *item == s.item => {
            let cancelled = &**reason == lince_content::files::CANCELLED;
            match s.pick.borrow_mut().take() {
                Some(Pick::Attach) if !cancelled => w.set(s.composer.note, Arc::from(&**reason)),
                Some(Pick::Save { fetch, status }) => {
                    w.cancel_fetch(fetch);
                    w.set(
                        status,
                        if cancelled {
                            Arc::from("Save dialog closed.")
                        } else {
                            Arc::from(&**reason)
                        },
                    );
                }
                _ => {}
            }
        }
        _ => {}
    }));
    let s = st.clone();
    w.effect(move |w| {
        let loading = w.get(s.composer.loading);
        if loading.is_empty() {
            return;
        }
        let mut still = Vec::new();
        let mut got: Vec<(Arc<str>, Arc<[u8]>)> = Vec::new();
        let mut failed: Option<Arc<str>> = None;
        for (id, name) in loading.iter().cloned() {
            match w.fetched(id) {
                None => still.push((id, name)),
                Some(Ok(bytes)) => got.push((name, bytes)),
                Some(Err(e)) => failed = Some(e),
            }
        }
        if still.len() == loading.len() {
            return;
        }
        w.untrack(|w| {
            for (id, _) in loading.iter().filter(|x| !still.iter().any(|y| y.0 == x.0)) {
                w.cancel_fetch(*id);
            }
            let mut ps = w.peek(s.composer.parts).unwrap_or_default();
            let used: usize = ps
                .iter()
                .filter_map(|p| {
                    if let Part::Attachment { size, .. } = p {
                        Some(*size)
                    } else {
                        None
                    }
                })
                .sum();
            let mut total = used;
            for (name, bytes) in got {
                if !parts::valid_file_name(&name) {
                    failed = Some(Arc::from(
                        "Choose a filename without a directory or control characters.",
                    ));
                    continue;
                }
                if total + bytes.len() > parts::MAX_BYTES {
                    failed = Some(Arc::from(
                        "Choose files totaling at most 4 MiB per message.",
                    ));
                    continue;
                }
                total += bytes.len();
                ps.push(Part::Attachment {
                    media_type: Arc::from(parts::media_type(&name)),
                    size: bytes.len(),
                    bytes: Some(bytes),
                    name,
                });
            }
            w.set(s.composer.parts, ps);
            w.set(s.composer.loading, still);
            if let Some(m) = failed {
                w.set(s.composer.note, m);
            }
            save(w, &s);
        });
    });
}

/// The clipboard type a pasted picture comes as (T49).
const IMAGE_MIMES: [&str; 1] = ["image/png"];
/// The most pixels a pasted picture may have (T49).
const MAX_PASTED_PIXELS: u64 = 16_000_000;
/// The name a pasted picture is attached under (T49).
const PASTED_NAME: &str = "pasted-image.png";

/// A PNG's width and height, from its header; `None` for anything else.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.len() < 24 || bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let side =
        |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    Some((side(16), side(20)))
}

/// Why a pasted picture is not attached (T49); `None`: it may be.
fn pasted_refusal(mime: &str, bytes: &[u8]) -> Option<&'static str> {
    if mime.is_empty() || bytes.is_empty() {
        return Some("Clipboard unavailable.");
    }
    match png_size(bytes) {
        None => Some("Clipboard image is not a PNG picture."),
        Some((0, _) | (_, 0)) => Some("Clipboard image has no pixels."),
        Some((width, height)) if u64::from(width) * u64::from(height) > MAX_PASTED_PIXELS => {
            Some("The clipboard image exceeds 16 million pixels.")
        }
        Some(_) => None,
    }
}

/// "Paste image" (T49): the clipboard's picture, attached as "pasted-image.png" within the
/// message's limits; the composer's note says why not.
fn paste_image(w: &mut World, st: &Rc<St>, button: NodeIdx) {
    let s = st.clone();
    w.paste_as(button, &IMAGE_MIMES, move |w, mime, bytes| {
        if let Some(why) = pasted_refusal(mime, &bytes) {
            return w.set(s.composer.note, Arc::from(why));
        }
        add(
            w,
            &s,
            Part::Attachment {
                name: Arc::from(PASTED_NAME),
                media_type: Arc::from("image/png"),
                size: bytes.len(),
                bytes: Some(bytes),
            },
        );
    });
}

/// Adds `part` to the draft's attached items.
fn add(w: &mut World, st: &Rc<St>, part: Part) -> bool {
    let mut ps = w.peek(st.composer.parts).unwrap_or_default();
    ps.push(part);
    if let Err(m) = parts::check(&ps) {
        w.set(st.composer.note, Arc::from(m));
        return false;
    }
    w.set(st.composer.parts, ps);
    w.set(st.composer.note, Arc::from(""));
    save(w, st);
    true
}

fn input(w: &mut World, parent: NodeIdx, name: &str, max: usize, multiline: bool) -> NodeIdx {
    let f = w.field(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
        kit::field_visual(),
        kit::text(13.0, kit::INK),
        FieldBinding::Local,
        multiline,
    );
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = max;
    }
    f
}

/// "Resource URL or Record UID" and "Add reference" (T51).
fn reference(w: &mut World, p: NodeIdx, st: &Rc<St>) {
    let r = kit::row(w, p, 6.0);
    let f = input(w, r, "Resource URL or Record UID", 8192, false);
    let s = st.clone();
    let go = move |w: &mut World| match parts::reference_from(&kit::field_text(w, f)) {
        Ok(part) => {
            if add(w, &s, part) {
                kit::set_field_text(w, f, "");
            }
        }
        Err(m) => w.set(s.composer.note, Arc::from(m)),
    };
    let go = Rc::new(go);
    let g = go.clone();
    kit::on_submit(w, f, move |w| g(w));
    kit::button(w, r, "Add reference", move |w| go(w));
}

/// "Step list · one step per line" and "Add step list" (T66).
fn step_list(w: &mut World, p: NodeIdx, st: &Rc<St>) {
    let f = input(
        w,
        p,
        "Step list · one step per line",
        parts::STEP_FIELD_MAX,
        true,
    );
    let s = st.clone();
    kit::button(w, p, "Add step list", move |w| {
        let text = w.field_text(f).unwrap_or("").to_string();
        match parts::steps_from(&text) {
            Ok(steps) => {
                if add(w, &s, Part::Steps(steps)) {
                    kit::set_field_text(w, f, "");
                }
            }
            Err(m) => w.set(s.composer.note, Arc::from(m)),
        }
    });
}

/// "Question form" (T68): a question, who answers, its fields, "Add question to draft".
fn question_form(
    w: &mut World,
    p: NodeIdx,
    st: &Rc<St>,
    open: Signal<bool>,
    kind: Signal<usize>,
    draft: Signal<QuestionDraft>,
) {
    let b = kit::button(w, p, "Question form", move |w| {
        let o = w.peek(open).unwrap_or(false);
        w.set(open, !o);
    });
    let s = st.clone();
    let slot = w.node(
        p,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    w.effect(move |w| {
        let is_open = w.get(open);
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some("Question form".into()),
                expanded: Some(is_open),
                ..Default::default()
            },
        );
        if !is_open {
            return;
        }
        let prompt = input(w, slot, "Question", 8192, true);
        let who = input(
            w,
            slot,
            "Who should answer? Use their Record's short name or identifier; me means yourself",
            256,
            false,
        );
        kit::set_field_text(w, who, "me");
        let label = input(w, slot, "Field label", 256, false);
        let choices = input(
            w,
            slot,
            "Choice options · one per line, only for choice fields",
            8192,
            true,
        );
        let types = kit::row(w, slot, 4.0);
        w.semantics(
            types,
            Semantics {
                role: Role::Group,
                name: Some("Field type".into()),
                ..Default::default()
            },
        );
        kit::label(w, types, 12.0, kit::INK, "Field type");
        let k = w.untrack(|w| w.peek(kind).unwrap_or(0));
        for (i, t) in FIELD_TYPES.iter().enumerate() {
            let tb = kit::button(w, types, t, move |w| w.set(kind, i));
            w.semantics(
                tb,
                Semantics {
                    role: Role::Button,
                    name: Some((*t).into()),
                    selected: Some(i == k),
                    ..Default::default()
                },
            );
            if i == k {
                w.set_visual(
                    tb,
                    Visual {
                        fill: kit::ACCENT,
                        ..kit::button_visual()
                    },
                );
            }
        }
        let s2 = s.clone();
        kit::button(w, slot, "Add required field", move |w| {
            let mut d = w.peek(draft).unwrap_or_default();
            if d.fields.len() >= MAX_QUESTION_FIELDS {
                w.set(
                    s2.composer.note,
                    Arc::from("A question can hold at most 32 fields."),
                );
                return;
            }
            let t = FIELD_TYPES[w.peek(kind).unwrap_or(0).min(FIELD_TYPES.len() - 1)];
            let cs: Vec<String> = w
                .field_text(choices)
                .unwrap_or("")
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect();
            d.fields
                .push((kit::field_text(w, label), t.to_string(), cs, true));
            w.set(draft, d);
            kit::set_field_text(w, label, "");
            kit::set_field_text(w, choices, "");
        });
        let list = w.node(
            slot,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
            Visual::NONE,
        );
        w.effect(move |w| {
            let d = w.get(draft);
            for (i, (l, t, _, _)) in d.fields.iter().enumerate() {
                let r = kit::row(w, list, 6.0);
                kit::label(
                    w,
                    r,
                    13.0,
                    kit::INK,
                    &format!("{} · {t}", if l.is_empty() { "Field" } else { l }),
                );
                let rm = kit::button(w, r, "Remove field", move |w| {
                    let mut d = w.peek(draft).unwrap_or_default();
                    if i < d.fields.len() {
                        d.fields.remove(i);
                        w.set(draft, d);
                    }
                });
                w.semantics(
                    rm,
                    Semantics {
                        role: Role::Button,
                        name: Some(format!("Remove field {}", i + 1).into()),
                        ..Default::default()
                    },
                );
            }
        });
        kit::label(
            w,
            slot,
            12.0,
            kit::INK,
            "Answers will be shared in this thread.",
        );
        let s3 = s.clone();
        kit::button(w, slot, "Add question to draft", move |w| {
            let d = w.peek(draft).unwrap_or_default();
            let text = w.field_text(prompt).unwrap_or("").to_string();
            match parts::question(&text, &kit::field_text(w, who), &d.fields) {
                Ok(q) => {
                    if add(w, &s3, q) {
                        w.set(draft, QuestionDraft::default());
                        w.set(open, false);
                    }
                }
                Err(m) => w.set(s3.composer.note, Arc::from(m)),
            }
        });
    });
}

/// The attached items (T53), each with "Remove"; a text or JSON attachment can become text.
fn attached(w: &mut World, p: NodeIdx, st: &Rc<St>) {
    let list = w.node(
        p,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Attached items".into()),
            ..Default::default()
        },
    );
    let s = st.clone();
    w.effect(move |w| {
        let ps = w.get(s.composer.parts);
        for (i, part) in ps.into_iter().enumerate() {
            let r = w.node(
                list,
                NodeKind::Box,
                LayoutStyle::row().w(Sizing::Fill(1.0)).gap(6.0).pad(2.0),
                Visual::NONE,
            );
            w.semantics(
                r,
                Semantics {
                    role: Role::ListItem,
                    ..Default::default()
                },
            );
            let l = w.label(
                r,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                kit::text(13.0, kit::INK),
                &part.item_label(),
            );
            w.semantics(
                l,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            if let Part::Attachment { media_type, .. } = &part
                && parts::is_text(media_type)
            {
                let s2 = s.clone();
                kit::button(w, r, "Convert this attachment to text", move |w| {
                    convert(w, &s2, i)
                });
            }
            let s3 = s.clone();
            let rm = kit::button(w, r, kit::tr(kit::Tr::Remove), move |w| {
                let mut ps = w.peek(s3.composer.parts).unwrap_or_default();
                if i < ps.len() {
                    ps.remove(i);
                    w.set(s3.composer.parts, ps);
                    save(w, &s3);
                }
            });
            w.semantics(
                rm,
                Semantics {
                    role: Role::Button,
                    name: Some(format!("Remove {}", i + 1).into()),
                    ..Default::default()
                },
            );
        }
    });
}

/// "Convert this attachment to text" (T53): "File snapshot: {name}\n{text}".
fn convert(w: &mut World, st: &Rc<St>, i: usize) {
    let mut ps = w.peek(st.composer.parts).unwrap_or_default();
    let refusal = match ps.get(i) {
        Some(Part::Attachment {
            name,
            media_type,
            bytes: Some(b),
            ..
        }) if parts::is_text(media_type) => match std::str::from_utf8(b) {
            Ok(t) => {
                ps[i] = Part::Text(Arc::from(format!("File snapshot: {name}\n{t}")));
                None
            }
            Err(_) => Some("This attachment is not UTF-8 text."),
        },
        Some(Part::Attachment { .. }) => Some("Only text attachments can be converted."),
        _ => Some("Choose a text attachment."),
    };
    match refusal {
        Some(m) => w.set(st.composer.note, Arc::from(m)),
        None => {
            if parts::check(&ps).is_err() {
                w.set(st.composer.note, Arc::from("A text part exceeds 64 KiB."));
                return;
            }
            w.set(st.composer.parts, ps);
            save(w, st);
        }
    }
}

/// "Commands" (T63, T64): a search and the commands; choosing one puts it in front of the text
/// (replacing a leading "/word") and turns literal text off.
fn command_list(w: &mut World, p: NodeIdx, st: &Rc<St>, open: Signal<bool>) {
    let b = kit::button(w, p, "Commands", move |w| {
        let o = w.peek(open).unwrap_or(false);
        w.set(open, !o);
    });
    let slot = w.node(
        p,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        let is_open = w.get(open);
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some("Commands".into()),
                expanded: Some(is_open),
                ..Default::default()
            },
        );
        if !is_open {
            return;
        }
        let search = input(
            w,
            slot,
            "Search commands · Tab or Enter inserts the first match",
            256,
            false,
        );
        kit::label(
            w,
            slot,
            12.0,
            kit::INK,
            "Selection only fills the draft. Sending an agent command can use tokens or tools.",
        );
        let list = w.node(
            slot,
            NodeKind::Box,
            LayoutStyle {
                max: [f32::INFINITY, 220.0],
                ..LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0).clip()
            },
            Visual::NONE,
        );
        let first: Rc<RefCell<Option<String>>> = Rc::default();
        let s2 = s.clone();
        let f2 = first.clone();
        w.effect(move |w| {
            let typed = w
                .field_value(search)
                .map(|(t, _)| t.to_lowercase())
                .unwrap_or_default();
            let mut choices: Vec<(String, String, String, String)> = COMMANDS
                .iter()
                .map(|&(n, t, d, i)| (n.into(), t.into(), d.into(), i.into()))
                .collect();
            if let Some(agent) = w.get(s2.agent) {
                choices.extend(agent.commands(w));
            }
            let matching = choices.into_iter().filter(|(n, t, d, _)| {
                typed.is_empty()
                    || [n, t, d]
                        .into_iter()
                        .any(|v| v.to_lowercase().contains(&typed))
            });
            f2.borrow_mut().take();
            for (name, target, description, insert) in matching {
                if f2.borrow().is_none() {
                    *f2.borrow_mut() = Some(insert.clone());
                }
                let s3 = s2.clone();
                let c = kit::button(w, list, &format!("{name} · {target}"), move |w| {
                    choose(w, &s3, &insert, open)
                });
                w.rows.handlers.entry(c).or_default().tooltip = Some(description.into());
            }
        });
        let s4 = s.clone();
        kit::on_submit(w, search, move |w| {
            if let Some(c) = first.borrow().as_deref() {
                choose(w, &s4, c, open);
            }
        });
    });
}

fn choose(w: &mut World, st: &Rc<St>, command: &str, open: Signal<bool>) {
    let field = st.composer.field.get();
    let text = w.field_text(field).unwrap_or("").to_string();
    let rest = match text.strip_prefix('/') {
        Some(r) => r
            .split_once(char::is_whitespace)
            .map_or("", |(_, rest)| rest)
            .trim_start()
            .to_string(),
        None => text.clone(),
    };
    kit::set_field_text(w, field, &format!("{command} {rest}"));
    w.set(st.composer.literal, false);
    w.set(open, false);
    w.set_focus(Some(field));
}

#[cfg(test)]
mod paste_tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&width.to_be_bytes());
        b.extend_from_slice(&height.to_be_bytes());
        b
    }

    #[test]
    fn a_pasted_picture_is_checked_by_its_header() {
        assert_eq!(pasted_refusal("", &[]), Some("Clipboard unavailable."));
        assert_eq!(
            pasted_refusal("image/png", b"not a picture, only some text"),
            Some("Clipboard image is not a PNG picture.")
        );
        assert_eq!(
            pasted_refusal("image/png", &png(0, 10)),
            Some("Clipboard image has no pixels.")
        );
        assert_eq!(
            pasted_refusal("image/png", &png(4001, 4000)),
            Some("The clipboard image exceeds 16 million pixels.")
        );
        assert_eq!(pasted_refusal("image/png", &png(4000, 4000)), None);
        assert_eq!(png_size(&png(640, 480)), Some((640, 480)));
    }
}
