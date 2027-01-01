use super::mentions;
use super::parts::{self, Part};
use super::turns::{Phase, Turn, visible_body};
use super::{Row, St, TRANSCRIPT, unsubscribe};
use crate::kit;
use lince_content::bus::{FieldId, RecordId, SubDemand, SubId, Value};
use lince_content::markdown::{self, Block, BlockKind, MdLook};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::vocab::{FileMode, FileScope, Mods, PopupSide, layer};
use lince_content::world::{FieldBinding, World};
use lince_controls::look::{self, copyable_output};
use lince_controls::popup::{self, PopupDef};
use serde_json::Value as J;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const UNREADABLE: &str = "Message contents are unavailable or use an unsupported format.";
const TEXT_PREVIEW: usize = 16_384;
const IMAGE_WIDTH: f32 = 480.0;
const TAIL: u64 = u64::MAX;
const READABLE: f32 = 720.0;
const FACE: f32 = 28.0;
const TRANSCRIPT_SHADE: u32 = lince_content::style::rgba(0, 0, 0, 28);

fn markdown_look(w: &World) -> MdLook {
    MdLook {
        body: kit::text(kit::LEAD, kit::INK),
        mono: TextStyle {
            face: w.mono_face,
            size: 14.0,
            line_height: 1.35,
            colour: kit::INK,
        },
        strong: kit::INK,
        emphasis: kit::INK,
        link: kit::ACCENT,
        code: kit::INK,
        muted: kit::MUTED,
        code_fill: 0,
        rule: kit::ACCENT,
    }
}

pub(super) fn row(
    w: &mut World,
    list: NodeIdx,
    index: Signal<u32>,
    rows: Memo<Vec<Row>>,
    st: &Rc<St>,
) -> NodeIdx {
    let layout = LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0);
    let row = w.owner_node(
        list,
        NodeKind::Box,
        if st.single {
            layout.max_w(READABLE)
        } else {
            layout
        },
        Visual::NONE,
    );
    w.semantics(
        row,
        Semantics {
            role: Role::ListItem,
            ..Default::default()
        },
    );
    let s = st.clone();
    w.effect(move |w| {
        let all = w.read(rows);
        let i = w.get(index) as usize;
        if all.get(i).is_some_and(|row| row.messages() > 0) {
            let from_newest = (all[i..].iter().map(Row::messages).sum::<usize>() - 1) as u32;
            let window = w.untrack(|w| w.peek(s.window).unwrap_or(super::PAGE));
            let needed = match &all[i] {
                Row::Turn(t) => t.root_window.max(from_newest + 1),
                _ => from_newest + 1,
            };
            if needed > window {
                w.set(
                    s.window,
                    needed.div_ceil(super::PAGE).saturating_mul(super::PAGE),
                );
            }
        }
    });
    let at = w.memo(move |w| {
        let all = w.read(rows);
        let i = w.get(index) as usize;
        (
            all.get(i).cloned(),
            i.checked_sub(1).and_then(|j| all.get(j).cloned()),
        )
    });
    if st.single {
        let s = st.clone();
        let handlers = w.rows.handlers.entry(row).or_default();
        handlers.focusable = true;
        handlers.key_mods = Some(Rc::new(move |w, _, key, mods, _| {
            if !matches!(key, 0x63 | 0x43)
                || !mods.has(Mods::CTRL)
                || mods.0 & (Mods::ALT | Mods::SHIFT | Mods::SUPER) != 0
                || w.focus.map(|f| f.1) != Some(row)
            {
                return false;
            }
            let id = match w.read(at).0 {
                Some(Row::Message(id)) => id,
                Some(Row::Turn(turn)) if turn.reply.is_some() => turn.reply.unwrap(),
                _ => return false,
            };
            copy_message(w, &s, id)
        }));
    }
    let s = st.clone();
    w.effect(move |w| match w.read(at) {
        (Some(Row::Message(r)), above) => message(w, row, r, above, &s, false),
        (Some(Row::Steps { ids, retries }), above) => steps(w, row, ids, retries, above, &s, false),
        (Some(Row::Turn(turn)), above) => turn_row(w, row, turn, above, &s),
        (Some(Row::Sending(id)), _) => sending(w, row, id, &s),
        _ => {}
    });
    row
}

fn sending(w: &mut World, row: NodeIdx, id: u64, st: &Rc<St>) {
    let Some(x) = w.get(st.sending).into_iter().find(|x| x.id == id) else {
        return;
    };
    let body = w.label(
        row,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(kit::LEAD, kit::INK),
        &x.draft.text,
    );
    w.semantics(
        body,
        Semantics {
            role: Role::Label,
            ..Default::default()
        },
    );
    for p in &x.draft.parts {
        kit::label(w, row, kit::SMALL, kit::INK, &p.item_label());
    }
    kit::label(w, row, kit::STATUS, kit::INK, "Sending…");
}

fn author(w: &mut World, row: NodeIdx, r: RecordId, above: Option<Row>, st: &St) {
    let f = st.f;
    let private = w.read(st.private);
    let name = st.text(w, r, f.author);
    let author = w.schema.id("author").filter(|_| st.single && !private);
    let uid = st.text(w, r, author);
    let previous = match &above {
        Some(Row::Message(id)) => Some(*id),
        Some(Row::Turn(turn)) => Some(turn.first),
        Some(Row::Steps { ids, .. }) => ids.last().copied(),
        _ => None,
    };
    let above_name = match above {
        Some(Row::Message(p)) => Some(st.text(w, p, f.author)),
        Some(Row::Turn(turn)) => Some(st.text(w, turn.first, f.author)),
        Some(Row::Steps { ids, .. }) => ids.last().map(|p| st.text(w, *p, f.author)),
        _ => None,
    };
    if above_name.as_deref() != Some(&*name)
        || previous.is_some_and(|id| st.text(w, id, author) != uid)
    {
        let who = w.node(
            row,
            NodeKind::Box,
            LayoutStyle {
                padding: [0.0, 10.0, 0.0, 0.0],
                ..LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .gap(8.0)
                    .align(Align::Start, Align::Centre)
            },
            Visual::NONE,
        );
        if st.single {
            if let Some(agent) = w.peek(st.agent).flatten() {
                agent.face(w, who, &uid, &name, FACE);
            }
        } else {
            w.node(
                who,
                NodeKind::Box,
                LayoutStyle::default().fixed(20.0, 20.0),
                Visual {
                    fill: kit::INK,
                    ..Visual::NONE
                },
            );
        }
        let shown: Arc<str> = if !name.is_empty() {
            name
        } else if private {
            Arc::from("Anonymous participant")
        } else {
            Arc::from("Unknown author")
        };
        let author_label = kit::label(w, who, kit::BODY, kit::INK, &shown);
        if st.single
            && let Some(agent) = w.peek(st.agent).flatten()
        {
            if !uid.is_empty() {
                agent.author_link(w, author_label, &uid, &shown);
            }
            let at = st.text(w, r, f.created);
            let said = agent.when(&at);
            if !said.is_empty() {
                kit::label(w, who, kit::SMALL, kit::MUTED, &said);
            }
        }
    }
}

fn disclosure(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<St>,
    key: (RecordId, bool, bool),
    label: &str,
    name: &str,
) -> Signal<bool> {
    let open = w.signal(
        st.disclosures
            .borrow()
            .get(&key)
            .copied()
            .unwrap_or(key.1 && !key.2),
    );
    let button = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .min_h(look::MIN_TARGET)
            .gap(6.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    lince_controls::icon::disclosure(w, button, open, kit::MUTED);
    w.label(
        button,
        LayoutStyle::default(),
        kit::text(kit::SMALL, kit::MUTED),
        label,
    );
    let st = st.clone();
    look::make_button(w, button, Some(name.into()), move |w| {
        let value = !w.peek(open).unwrap_or(false);
        st.disclosures.borrow_mut().insert(key, value);
        w.set(open, value);
    });
    let name = name.to_owned();
    w.effect(move |w| {
        let expanded = w.get(open);
        let verb = if expanded { "Hide" } else { "Show" };
        w.semantics(
            button,
            Semantics {
                role: Role::Button,
                name: Some(format!("{verb} {name}").into()),
                expanded: Some(expanded),
                ..Default::default()
            },
        );
    });
    open
}

fn child(w: &mut World, parent: NodeIdx, r: RecordId, st: &Rc<St>, tool: bool) {
    let item = w.owner_node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(2.),
        Visual::NONE,
    );
    w.rows.handlers.entry(item).or_default().focusable = true;
    message(w, item, r, Some(Row::Message(r)), st, tool);
}

fn turn_row(w: &mut World, row: NodeIdx, turn: Rc<Turn>, above: Option<Row>, st: &Rc<St>) {
    let first = turn.first;
    if turn.phases.is_empty() {
        return message(w, row, first, above, st, false);
    }
    let prior = Some(Row::Message(first));
    author(w, row, first, above, st);
    if let [Phase::Workspace { ids, retries }] = turn.phases.as_slice()
        && !turn.active
    {
        steps(w, row, ids.clone(), *retries, prior.clone(), st, false);
    } else {
        let activity = w.node(
            row,
            NodeKind::Box,
            LayoutStyle {
                padding: [FACE, 0., 0., 0.],
                ..LayoutStyle::column().w(Sizing::Fill(1.)).gap(2.)
            },
            Visual::NONE,
        );
        let mut tools = 0;
        let mut updates = 0;
        for step in &turn.phases {
            match step {
                Phase::Workspace { ids, .. } => tools += ids.len(),
                Phase::Tools(ids) => tools += ids.len(),
                _ => updates += 1,
            }
        }
        let mut labels = Vec::new();
        if updates > 0 {
            labels.push(amount(updates, "update"));
        }
        if tools > 0 {
            labels.push(amount(tools, "tool call"));
        }
        if turn.interrupted {
            labels.push("Stopped".into());
        }
        let open = disclosure(
            w,
            activity,
            st,
            (first, turn.active, false),
            &labels.join(" · "),
            "Fiote activity",
        );
        let st = st.clone();
        let work = turn.clone();
        w.effect(move |w| {
            if !w.get(open) {
                for phase in &work.phases {
                    match phase {
                        Phase::Tools(ids) => collapsed_status(w, activity, &st, ids),
                        Phase::Workspace { ids, .. } => {
                            close_transcripts(w, &st, ids);
                            collapsed_status(w, activity, &st, &ids[ids.len() - 1..])
                        }
                        _ => {}
                    }
                }
                return;
            }
            let group = look::column(w, activity, 4.);
            for phase in &work.phases {
                match phase {
                    Phase::Comment { root, start, end } => {
                        let body = w.untrack(|w| st.text(w, *root, st.f.body));
                        if let Some(text) = body
                            .get(*start..*end)
                            .map(str::trim)
                            .filter(|text| !text.is_empty())
                        {
                            let label = look::paragraph(w, group, kit::BODY, kit::MUTED, text);
                            copyable_output(w, label);
                        }
                    }
                    Phase::Update(id) => child(w, group, *id, &st, false),
                    Phase::Tools(ids) => {
                        let tools = look::column(w, group, 2.);
                        let label = amount(ids.len(), "tool call");
                        let expanded =
                            disclosure(w, tools, &st, (ids[0], work.active, true), &label, &label);
                        let owner = st.clone();
                        let ids = ids.clone();
                        w.effect(move |w| {
                            if w.get(expanded) {
                                for &id in &ids {
                                    child(w, tools, id, &owner, true);
                                }
                            } else {
                                collapsed_status(w, tools, &owner, &ids);
                            }
                        });
                    }
                    Phase::Workspace { ids, retries } => steps(
                        w,
                        group,
                        ids.clone(),
                        *retries,
                        Some(Row::Message(first)),
                        &st,
                        work.active,
                    ),
                }
            }
        });
    }
    if let Some(reply) = turn.reply {
        message(w, row, reply, prior, st, false);
    }
}

fn amount(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

fn steps(
    w: &mut World,
    row: NodeIdx,
    ids: Rc<[RecordId]>,
    retries: usize,
    above: Option<Row>,
    st: &Rc<St>,
    active: bool,
) {
    let Some(&last) = ids.last() else { return };
    author(w, row, ids[0], above, st);
    let row = look::column(w, row, 2.);
    let step = st.text(w, last, st.f.tool);
    let data: J = serde_json::from_str(&step).unwrap_or_default();
    let outcome = data["on_canvas"].as_str().unwrap_or("Workspace");
    let line = w.node(
        row,
        NodeKind::Box,
        LayoutStyle {
            padding: [28.0, 0.0, 0.0, 0.0],
            ..LayoutStyle::wrap()
                .w(Sizing::Fill(1.0))
                .gaps(8.0, 2.0)
                .align(Align::Start, Align::Centre)
        },
        Visual::NONE,
    );
    if retries == 0 || outcome != "Saved a Custom Castle" {
        kit::label(w, line, kit::SMALL, kit::MUTED, outcome);
    }
    if retries != 0 {
        let verb = match outcome {
            "Saved a Custom Castle" | "Added a copy" => "Saved",
            _ => "Updated",
        };
        let note = match retries {
            1 => format!("{verb} after one retry"),
            2 => format!("{verb} after two retries"),
            n => format!("{verb} after {n} retries"),
        };
        kit::label(w, line, kit::SMALL, kit::MUTED, &note);
    }
    let label = amount(ids.len(), "step");
    let open = disclosure(w, line, st, (ids[0], active, true), &label, &label);
    let st = st.clone();
    w.effect(move |w| {
        if !w.get(open) {
            close_transcripts(w, &st, &ids);
            return;
        }
        let mut above = ids[0];
        for &id in ids.iter() {
            let child = w.owner_node(
                row,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
                Visual::NONE,
            );
            w.rows.handlers.entry(child).or_default().focusable = true;
            message(w, child, id, Some(Row::Message(above)), &st, true);
            above = id;
        }
    });
}

fn copy_message(w: &mut World, st: &St, id: RecordId) -> bool {
    let text = visible_body(w, st, id);
    if text.is_empty() {
        return false;
    }
    w.copy_text(&text);
    true
}

fn message(
    w: &mut World,
    row: NodeIdx,
    r: RecordId,
    above: Option<Row>,
    st: &Rc<St>,
    in_steps: bool,
) {
    let item = row;
    let private = w.read(st.private);
    author(w, row, r, above, st);
    let row = w.node(
        row,
        NodeKind::Box,
        LayoutStyle {
            padding: [28.0, 0.0, 0.0, 0.0],
            ..LayoutStyle::column().w(Sizing::Fill(1.0))
        },
        Visual::NONE,
    );
    let note = w.signal(Arc::<str>::from(""));
    let blocks = body(w, row, r, st);
    links(w, row, r, st);
    plan(w, row, r, st);
    content(w, row, r, st, note);
    tool(w, row, r, st, in_steps);
    if st.single
        && let Some(agent) = w.peek(st.agent).flatten()
    {
        let slot = w.node(row, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
        w.effect(move |w| {
            let said = agent.waits(w, r);
            if !said.is_empty() {
                w.untrack(|w| kit::label(w, slot, kit::STATUS, kit::MUTED, &said));
            }
        });
    }
    if st.single {
        message_menu(w, item, r, st, blocks, private, in_steps);
    } else {
        let bar = w.node(row, NodeKind::Box, LayoutStyle::row().gap(8.), Visual::NONE);
        let action = || LayoutStyle {
            padding: [0., 2., 0., 2.],
            ..LayoutStyle::row()
        };
        for (name, label, edit) in message_changes(private) {
            let s = st.clone();
            let button = super::bare_control(w, bar, action(), 14., label, move |w| {
                change_message(w, &s, r, edit)
            });
            w.semantics(
                button,
                Semantics {
                    role: Role::Button,
                    name: Some(name.into()),
                    ..Default::default()
                },
            );
        }
    }
    let ask = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        if w.get(s.confirm_message) != Some(r) {
            return;
        }
        let question = if private { "Delete this retained Message on your devices? This cannot erase the other person's copy." } else { "Delete this message Record?" };
        let c = w.node(ask, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(6.0).align(Align::Start, Align::Centre), Visual::NONE);
        kit::label(w, c, kit::BODY, kit::INK, question);
        let s2 = s.clone();
        super::control(w, c, LayoutStyle::row(), "Delete Record", move |w| {
            let mut d = w.peek(s2.deleted).unwrap_or_default();
            d.push(r);
            w.set(s2.deleted, d);
            w.set(s2.confirm_message, None);
            w.delete_record(r);
        });
        let s3 = s.clone();
        super::control(w, c, LayoutStyle::row(), kit::tr(kit::Tr::Cancel), move |w| w.set(s3.confirm_message, None));
    });
    let s = st.clone();
    let state_line = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    w.effect(move |w| {
        if &*s.text(w, r, s.f.state) == "interrupted" {
            let explained = s.single && {
                let body = s.text(w, r, s.f.body);
                let end = body.rsplit("\n\n").next().unwrap_or_default();
                end == "Stopped by you."
                    || end.starts_with("Fiote could not answer: ")
                    || end.starts_with("Fiote could not start: ")
                    || end.starts_with("Fiote stopped: ")
            };
            if !explained {
                kit::label(w, state_line, kit::STATUS, kit::INK, "Interrupted");
            }
        }
        let delivery = s.text(w, r, s.f.delivery);
        if private && !delivery.is_empty() {
            let open = w.signal(false);
            let b = kit::button(w, state_line, "Review private delivery", move |w| {
                let o = w.peek(open).unwrap_or(false);
                w.set(open, !o);
            });
            let error = s.text(w, r, s.f.delivery_error);
            let details = w.node(
                state_line,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            w.effect(move |w| {
                let o = w.get(open);
                w.semantics(
                    b,
                    Semantics {
                        role: Role::Button,
                        name: Some("Review private delivery".into()),
                        expanded: Some(o),
                        ..Default::default()
                    },
                );
                if o {
                    kit::label(w, details, kit::STATUS, kit::INK, &delivery);
                    if !error.is_empty() {
                        kit::label(w, details, kit::STATUS, kit::DANGER, &error);
                    }
                }
            });
        }
        let n = w.get(note);
        if !n.is_empty() {
            let l = kit::label(w, state_line, kit::STATUS, kit::INK, &n);
            w.semantics(
                l,
                Semantics {
                    role: Role::Label,
                    name: Some("Message note".into()),
                    value: Some(n),
                    live: Some(Live::Polite),
                    ..Default::default()
                },
            );
        }
    });
}

fn message_changes(private: bool) -> impl Iterator<Item = (&'static str, &'static str, bool)> {
    [
        ("Edit message", kit::tr(kit::Tr::Edit), true),
        ("Delete message", kit::tr(kit::Tr::Delete), false),
    ]
    .into_iter()
    .filter(move |(_, _, edit)| !private || !edit)
}

fn change_message(w: &mut World, st: &St, id: RecordId, edit: bool) {
    if edit {
        let editing = w.peek(st.editing).flatten();
        w.set(st.editing, (editing != Some(id)).then_some(id));
    } else {
        w.set(st.confirm_message, Some(id));
    }
}

fn message_menu(
    w: &mut World,
    row: NodeIdx,
    id: RecordId,
    st: &Rc<St>,
    blocks: Signal<Arc<[Block]>>,
    private: bool,
    in_steps: bool,
) {
    let open = Rc::new(Cell::new(None));
    let current = open.clone();
    let st = st.clone();
    w.rows.handlers.entry(row).or_default().context = Some(Rc::new(move |w, anchor, point| {
        let (copy, count) = w.with(blocks, |all| {
            (!in_steps && !all.is_empty(), code_blocks(all).count())
        });
        let lines = message_changes(private).count() + if copy { 1 + count } else { 0 };
        let theme = w.theme_of(st.item);
        let height = (look::BODY * theme.font() * look::LINE_HEIGHT
            + 2. * look::BUTTON_PAD[1] * theme.padding())
        .max(look::BUTTON_MIN_H);
        let def = PopupDef {
            title: "Message actions".into(),
            size: [
                180. * theme.font(),
                height * lines.min(8) as f32 + 8. * theme.padding() + 2.,
            ],
            side: PopupSide::Below,
            layer: layer::MENU,
        };
        let thread = st.clone();
        let closed = current.clone();
        let menu = popup::open_at(
            w,
            anchor,
            point,
            def,
            Rc::new(move |w, menu, root| {
                w.set_layout(
                    root,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.))
                        .h(Sizing::Fill(1.))
                        .pad(4.),
                );
                w.set_visual(root, look::floating_visual());
                let list = w.node(
                    root,
                    NodeKind::Scroll,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.))
                        .h(Sizing::Fill(1.))
                        .scroll_y()
                        .clip(),
                    Visual::NONE,
                );
                let mut first = None;
                let mut action =
                    |w: &mut World, label: &str, name: &str, run: Rc<dyn Fn(&mut World)>| {
                        let n = w.label(
                            list,
                            look::button_layout().w(Sizing::Fill(1.)),
                            look::text(look::BODY, look::INK),
                            label,
                        );
                        look::make_button(w, n, Some(name.into()), move |w| {
                            popup::close(w, menu);
                            run(w);
                        });
                        look::hover_visual(
                            w,
                            n,
                            Visual::NONE,
                            Visual {
                                fill: look::SELECTED,
                                ..Visual::NONE
                            },
                        );
                        first.get_or_insert(n);
                    };
                if copy {
                    let s = thread.clone();
                    action(
                        w,
                        "Copy message",
                        "Copy message",
                        Rc::new(move |w| {
                            copy_message(w, &s, id);
                        }),
                    );
                    for i in 0..count {
                        let label = if count == 1 {
                            "Copy code".to_owned()
                        } else {
                            format!("Copy code {}", i + 1)
                        };
                        action(
                            w,
                            &label,
                            &label,
                            Rc::new(move |w| {
                                if let Some(text) =
                                    w.with(blocks, |all| code_blocks(all).nth(i).cloned())
                                {
                                    w.copy_text(&text);
                                }
                            }),
                        );
                    }
                }
                for (name, label, edit) in message_changes(private) {
                    let s = thread.clone();
                    action(
                        w,
                        label,
                        name,
                        Rc::new(move |w| change_message(w, &s, id, edit)),
                    );
                }
                popup::escape_closes(
                    w,
                    root,
                    Rc::new(move |w| {
                        popup::close(w, menu);
                        if w.rows.is_live(row) {
                            w.set_focus(Some(row));
                        }
                    }),
                );
                w.set_focus(first);
            }),
            Some(Rc::new(move |_| closed.set(None))),
        );
        current.set(menu);
    }));
    w.on_cleanup(move |w| {
        if let Some(menu) = open.take() {
            popup::close(w, menu);
        }
        if let Some(h) = w.rows.handlers.get_mut(&row) {
            h.context = None;
        }
    });
}

fn code_blocks(blocks: &[Block]) -> impl Iterator<Item = &Arc<str>> {
    blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::Code { .. }) && !b.text.is_empty())
        .map(|b| &b.text)
}

fn body(w: &mut World, row: NodeIdx, r: RecordId, st: &Rc<St>) -> Signal<Arc<[Block]>> {
    let blocks: Signal<Arc<[Block]>> = w.signal(Arc::from([]));
    let slot = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(0.0),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        let editing = w.get(s.editing) == Some(r);
        let Some(b) = s.f.body else { return };
        if editing {
            let f = w.field(
                slot,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(6.0),
                Visual::NONE,
                kit::text(kit::LEAD, kit::INK),
                FieldBinding::Cell {
                    record: r,
                    field: b,
                },
                true,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Message text".into()),
                    ..Default::default()
                },
            );
            if let Some(fs) = w.fields.get_mut(&f) {
                fs.field.max_chars = super::MESSAGE_MAX;
            }
            w.set_focus(Some(f));
            let save = w.bound_label(
                slot,
                LayoutStyle::default(),
                kit::text(kit::STATUS, kit::INK),
                move |w| {
                    let status = w.save_status_tracked(r, b);
                    let l = status.label();
                    if l == "Saved" {
                        Arc::from("")
                    } else {
                        Arc::from(l)
                    }
                },
            );
            w.semantics(
                save,
                Semantics {
                    role: Role::Label,
                    name: Some("Message save state".into()),
                    live: Some(Live::Polite),
                    ..Default::default()
                },
            );
            return;
        }
        if s.single && !s.ids(w, r, s.f.transcript).is_empty() {
            return;
        }
        let look = markdown_look(w);
        let cut: Rc<RefCell<Arc<str>>> = Rc::default();
        let job: Rc<Cell<Option<lince_content::jobs::JobId>>> = Rc::default();
        let c = cut.clone();
        let reader = s.clone();
        w.effect(move |w| {
            let t = visible_body(w, &reader, r);
            if let Some(j) = job.take() {
                w.cancel_job(j);
            }
            let small_append = {
                let previous = c.borrow();
                if *previous == t {
                    return;
                }
                t.len() <= markdown::INLINE_PARSE_BYTES * 16
                    && t.len().saturating_sub(previous.len()) <= markdown::INLINE_PARSE_BYTES
                    && t.starts_with(previous.as_ref())
            };
            if t.len() <= markdown::INLINE_PARSE_BYTES || small_append {
                let old = w.peek(blocks).unwrap_or_else(|| Arc::from([]));
                let was = c.replace(t.clone());
                let parsed = Arc::<[Block]>::from(if old.is_empty() || was.is_empty() {
                    markdown::parse(&t)
                } else {
                    markdown::recut(&was, &old, &t)
                });
                if *old != *parsed {
                    w.set(blocks, parsed);
                }
            } else {
                let (j2, c2) = (job.clone(), c.clone());
                let src = t.clone();
                let id = w.job(
                    move || Arc::<[Block]>::from(markdown::parse(&src)),
                    move |w: &mut World, parsed: Arc<[Block]>| {
                        j2.set(None);
                        c2.replace(t);
                        w.set(blocks, parsed);
                    },
                );
                job.set(Some(id));
            }
        });
        let col = w.node(
            slot,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0),
            Visual::NONE,
        );
        let thread = s.clone();
        w.copyable_text(col, move |w| {
            copy_message(w, &thread, r);
        });
        let generation = w.signal(0u64);
        let tail: Rc<Cell<NodeIdx>> = Rc::new(Cell::new(lince_content::rows::NIL));
        let shown: Rc<RefCell<Option<(Block, bool)>>> = Rc::default();
        let state = s.f.state;
        let writing =
            move |w: &mut World| state.is_some_and(|f| &*w.cell(r, f).display() == "writing");
        let (t2, s2) = (tail.clone(), shown.clone());
        let look2 = look;
        kit::keyed(
            w,
            col,
            move |w| {
                let g = w.get(generation);
                w.with(blocks, |b| {
                    b.iter()
                        .enumerate()
                        .map(|(i, x)| if i + 1 == b.len() { TAIL - g } else { x.id })
                        .collect::<Vec<u64>>()
                })
            },
            move |w, parent, key| {
                let all = w.peek(blocks).unwrap_or_else(|| Arc::from([]));
                if key == TAIL - w.peek(generation).unwrap_or(0) {
                    let owned = w.untrack(|w| writing(w));
                    let row = match all.last() {
                        Some(b) if owned => w.md_block_owned(parent, b, &look2, None),
                        Some(b) => w.md_block(parent, b, &look2, None),
                        None => w.node(parent, NodeKind::Box, LayoutStyle::default(), Visual::NONE),
                    };
                    w.selectable_block(col, row);
                    t2.set(row);
                    *s2.borrow_mut() = all.last().cloned().map(|b| (b, owned));
                    return row;
                }
                match all.iter().find(|x| x.id == key) {
                    Some(b) => {
                        let row = w.md_block(parent, b, &look2, None);
                        w.selectable_block(col, row);
                        row
                    }
                    None => w.node(parent, NodeKind::Box, LayoutStyle::default(), Visual::NONE),
                }
            },
        );
        w.effect(move |w| {
            let now = w.with(blocks, |b| b.last().cloned());
            let owned = writing(w);
            w.untrack(|w| {
                let was = shown.borrow().clone();
                match (was, now) {
                    (Some((was, o)), Some(now))
                        if o == owned
                            && (was == now || w.md_block_update(tail.get(), &was, &now, &look)) =>
                    {
                        *shown.borrow_mut() = Some((now, owned))
                    }
                    (None, _) | (_, None) => {}
                    _ => {
                        let g = w.peek(generation).unwrap_or(0);
                        w.set(generation, g + 1);
                    }
                }
            });
        });
    });
    blocks
}

fn links(w: &mut World, row: NodeIdx, r: RecordId, st: &Rc<St>) {
    let slot = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        let ids = s.ids(w, r, s.f.mentions);
        if ids.is_empty() {
            return;
        }
        let body = w.untrack(|w| s.text(w, r, s.f.body));
        let shown = visible_body(w, &s, r);
        let prefix = body.strip_suffix(&*shown).unwrap_or_default();
        let hidden = mentions::linked_labels(prefix).len();
        for (label, id) in mentions::linked_labels(&shown)
            .into_iter()
            .zip(ids.into_iter().skip(hidden))
        {
            let s2 = s.clone();
            let b = kit::button(w, slot, &label, move |w| s2.open(w, id));
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(format!("Open {label}").into()),
                    ..Default::default()
                },
            );
        }
    });
}

fn plan(w: &mut World, row: NodeIdx, r: RecordId, st: &Rc<St>) {
    let slot = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        let text = s.text(w, r, s.f.plan);
        if text.trim().is_empty() {
            return;
        }
        let Ok(v) = serde_json::from_str::<J>(&text) else {
            return;
        };
        if v.is_null() {
            return;
        }
        kit::label(
            w,
            slot,
            kit::BODY,
            kit::INK,
            &format!(
                "Agent plan · {} · read-only",
                v["state"].as_str().unwrap_or("unknown")
            ),
        );
        if let Some(steps) = v["steps"].as_array() {
            let lines: Vec<String> = steps
                .iter()
                .map(|x| {
                    format!(
                        "[{}] {} ({})",
                        label_of(x["status"].as_str().unwrap_or("")),
                        x["content"].as_str().unwrap_or(""),
                        capital(x["priority"].as_str().unwrap_or("medium"))
                    )
                })
                .collect();
            if !lines.is_empty() {
                kit::label(w, slot, kit::SMALL, kit::INK, &lines.join("\n"));
            }
        }
    });
}

fn label_of(status: &str) -> &'static str {
    match status {
        "in_progress" => "InProgress",
        "completed" => "Completed",
        _ => "Pending",
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

fn content(w: &mut World, row: NodeIdx, r: RecordId, st: &Rc<St>, note: Signal<Arc<str>>) {
    let slot = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        let Some(pf) = s.f.parts else { return };
        let field = w.cell(r, pf).display();
        if field.trim().is_empty() {
            return;
        }
        let Some(list) = parts::parse_stored(&field) else {
            kit::label(w, slot, kit::SMALL, kit::INK, UNREADABLE);
            return;
        };
        let ids = s.ids(w, r, s.f.mentions);
        let body_links = w.untrack(|w| mentions::linked_labels(&s.text(w, r, s.f.body)).len());
        let mut refs = ids.into_iter().skip(body_links);
        for (i, part) in list.into_iter().enumerate() {
            match part {
                Part::Text(t) => {
                    let l = w.label(
                        slot,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        kit::text(kit::BODY, kit::INK),
                        &t,
                    );
                    w.semantics(
                        l,
                        Semantics {
                            role: Role::Label,
                            ..Default::default()
                        },
                    );
                }
                Part::Reference { name, uri } => {
                    kit::label(
                        w,
                        slot,
                        kit::SMALL,
                        kit::INK,
                        &format!("{name}\nReference: {uri}"),
                    );
                    if uri.starts_with("record:")
                        && let Some(id) = refs.next()
                    {
                        let s2 = s.clone();
                        let b = kit::button(w, slot, "Open Record", move |w| s2.open(w, id));
                        w.semantics(
                            b,
                            Semantics {
                                role: Role::Button,
                                name: Some(format!("Open Record {name}").into()),
                                ..Default::default()
                            },
                        );
                    }
                }
                Part::Attachment {
                    name,
                    media_type,
                    size,
                    ..
                } => attachment(w, slot, r, i, name, media_type, size, &s),
                Part::Steps(steps) => {
                    kit::label(
                        w,
                        slot,
                        kit::SMALL,
                        kit::INK,
                        "Step list · author can change status",
                    );
                    for (k, step) in steps.into_iter().enumerate() {
                        let line = kit::row(w, slot, 6.0);
                        kit::label(
                            w,
                            line,
                            kit::SMALL,
                            kit::INK,
                            &format!(
                                "{} · {} · {}",
                                step.content,
                                step.state.label(),
                                capital(&step.priority)
                            ),
                        );
                        let s2 = s.clone();
                        let b = kit::button(w, line, "Change status", move |w| {
                            change_step(w, &s2, r, pf, i, k, step.state.next(), note)
                        });
                        w.semantics(
                            b,
                            Semantics {
                                role: Role::Button,
                                name: Some(format!("Change status of {}", step.content).into()),
                                ..Default::default()
                            },
                        );
                    }
                }
                Part::Question(q) => question(w, slot, r, (pf, i), &q, note, &s),
            }
        }
    });
}

#[allow(
    clippy::too_many_arguments,
    reason = "the part's place and where its refusal shows"
)]
fn change_step(
    w: &mut World,
    _st: &Rc<St>,
    r: RecordId,
    pf: FieldId,
    part: usize,
    step: usize,
    state: parts::StepState,
    note: Signal<Arc<str>>,
) {
    let field = w.store.peek(r, pf).display();
    let Some(next) = parts::with_step_state(&field, part, step, state) else {
        w.set(note, Arc::from("This message part is no longer available."));
        return;
    };
    let id = w.mutate(r, pf, Value::Text(Arc::from(next)));
    w.set(note, Arc::from(""));
    w.on_receipt(id, move |w, result| {
        if let Err(e) = result {
            w.set(note, e);
        }
    });
}

fn question(
    w: &mut World,
    slot: NodeIdx,
    r: RecordId,
    (pf, part): (FieldId, usize),
    q: &J,
    note: Signal<Arc<str>>,
    st: &St,
) {
    let prompt = q["prompt"].as_str().unwrap_or("");
    let state = q["state"].as_str().unwrap_or("pending");
    kit::label(w, slot, kit::BODY, kit::INK, prompt);
    let responder = q["responder"].as_str().unwrap_or("");
    if st.single {
        let (agent, id, status) = (st.agent, responder.to_owned(), state.to_owned());
        kit::value_label(
            w,
            slot,
            LayoutStyle::default(),
            12.,
            kit::INK,
            "Question status",
            move |w| {
                let local = w.get(agent).is_some_and(|a| a.is_local_person(w, &id));
                let who = if local { "you" } else { &id };
                format!("For {who} · {status}").into()
            },
        );
    } else {
        kit::label(
            w,
            slot,
            kit::STATUS,
            kit::INK,
            &format!("For {responder} · {state}"),
        );
    }
    if state != "pending" {
        return;
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    if q["expires_ms"].as_u64().is_some_and(|e| e <= now_ms) {
        kit::label(
            w,
            slot,
            kit::STATUS,
            kit::INK,
            "This request expired. Ask for a new question.",
        );
        return;
    }
    let form =
        match lince_controls::question::question_form(w, slot, &q["schema"].to_string(), None) {
            Ok(f) => f,
            Err(e) => {
                kit::label(w, slot, kit::STATUS, kit::DANGER, &e);
                return;
            }
        };
    kit::label(
        w,
        slot,
        kit::STATUS,
        kit::INK,
        "Review your answers before submitting. They are shared with this thread.",
    );
    let bar = if st.single {
        lince_controls::look::wrap_row(w, slot)
    } else {
        kit::row(w, slot, 8.0)
    };
    for (label, to) in [
        ("Submit answers", "answered"),
        ("Decline", "declined"),
        ("Cancel question", "cancelled"),
    ] {
        let form = form.clone();
        kit::button(w, bar, label, move |w| {
            let answers = if to == "answered" {
                let Some(answers) = form.submit(w) else {
                    return;
                };
                Some(answers)
            } else {
                None
            };
            let field = w.store.peek(r, pf).display();
            let Some(next) = parts::with_question_state(&field, part, to, answers) else {
                w.set(note, Arc::from("This question is no longer available."));
                return;
            };
            let id = w.mutate(r, pf, Value::Text(Arc::from(next)));
            w.set(note, Arc::from(""));
            w.on_receipt(id, move |w, result| {
                if let Err(e) = result {
                    w.set(note, e);
                }
            });
        });
    }
}

pub fn attachment_source(r: RecordId, index: usize) -> String {
    format!("message-attachment:{r}:{index}")
}

#[allow(clippy::too_many_arguments, reason = "the part's fields")]
fn attachment(
    w: &mut World,
    slot: NodeIdx,
    r: RecordId,
    index: usize,
    name: Arc<str>,
    media_type: Arc<str>,
    size: usize,
    st: &Rc<St>,
) {
    if size > parts::MAX_BYTES {
        return;
    }
    let card = w.node(
        slot,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(6.0).gap(4.0),
        kit::card_visual(),
    );
    kit::label(
        w,
        card,
        kit::SMALL,
        kit::INK,
        &format!("{name} · {media_type} · {size} bytes"),
    );
    let open = w.signal(false);
    let bar = kit::row(w, card, 8.0);
    kit::button(w, bar, "Preview / play", move |w| w.set(open, true));
    let saving = w.signal(Arc::<str>::from(""));
    let s = st.clone();
    let playable = media_type.starts_with("audio/")
        || media_type.starts_with("video/")
        || &*media_type == "image/gif";
    kit::button(w, bar, "Save attachment", move |w| {
        if playable {
            w.set(open, false);
        }
        save_attachment(w, &s, r, index, saving);
    });
    kit::button(w, bar, "Close preview / stop", move |w| w.set(open, false));
    let state = w.bound_label(
        card,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(kit::STATUS, kit::INK),
        move |w| w.get(saving),
    );
    w.semantics(
        state,
        Semantics {
            role: Role::Label,
            name: Some("Attachment status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let item = st.item;
    let view = w.node(
        card,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    w.effect(move |w| {
        if !w.get(open) {
            return;
        }
        if (media_type.starts_with("audio/")
            || media_type.starts_with("video/")
            || &*media_type == "image/gif")
            && let Some(player) = w.ext::<lince_component_hosts::MediaPreview>()
        {
            (player.0)(w, item, view, &attachment_source(r, index));
            return;
        }
        if !media_type.starts_with("image/") && !parts::is_text(&media_type) {
            kit::label(
                w,
                view,
                kit::STATUS,
                kit::INK,
                "Save this attachment to open it in a supporting application.",
            );
            return;
        }
        let id = w.fetch(&attachment_source(r, index), parts::MAX_BYTES as u64);
        w.on_cleanup(move |w| w.cancel_fetch(id));
        let media_type = media_type.clone();
        let name = name.clone();
        w.effect(move |w| match w.fetched(id) {
            None => {
                kit::label(w, view, kit::STATUS, kit::INK, "Loading attachment…");
            }
            Some(Err(e)) => {
                kit::label(w, view, kit::STATUS, kit::DANGER, &e);
            }
            Some(Ok(bytes)) if media_type.starts_with("image/") => {
                let key = w.image_from_bytes(bytes);
                let img = w.image(
                    view,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .max_w(IMAGE_WIDTH)
                        .h(Sizing::Fit),
                    Visual::NONE,
                    key,
                    lince_content::image::ImageFit::Contain,
                );
                w.semantics(
                    img,
                    Semantics {
                        role: Role::Image,
                        name: Some(name.clone()),
                        ..Default::default()
                    },
                );
            }
            Some(Ok(bytes)) => {
                let text = String::from_utf8_lossy(&bytes);
                let shown: String = text.chars().take(TEXT_PREVIEW).collect();
                let l = w.label(
                    view,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    kit::text(kit::SMALL, kit::INK),
                    &shown,
                );
                w.semantics(
                    l,
                    Semantics {
                        role: Role::Label,
                        name: Some("Attachment text".into()),
                        ..Default::default()
                    },
                );
            }
        });
    });
}

fn save_attachment(
    w: &mut World,
    st: &Rc<St>,
    r: RecordId,
    index: usize,
    status: Signal<Arc<str>>,
) {
    let fetch = w.fetch(&attachment_source(r, index), parts::MAX_BYTES as u64);
    w.set(status, Arc::from("Loading attachment…"));
    if let Some(super::Pick::Save { fetch: old, .. }) = st
        .pick
        .borrow_mut()
        .replace(super::Pick::Save { fetch, status })
    {
        w.cancel_fetch(old);
    }
    w.pick_file(st.item, FileMode::Create, FileScope::File, false);
}

pub(super) fn write_attachment(w: &mut World, fetch: u64, target: &str, status: Signal<Arc<str>>) {
    match w.untrack(|w| w.fetched(fetch)) {
        Some(Ok(bytes)) => {
            let id = w.save_file(target, bytes, None);
            w.set(status, Arc::from("Saving attachment…"));
            w.on_saved(id, move |w, outcome| {
                let m = match outcome {
                    lince_content::bus::SaveOutcome::Accepted { .. } => {
                        Arc::from("Attachment saved")
                    }
                    lince_content::bus::SaveOutcome::Changed(m)
                    | lince_content::bus::SaveOutcome::Refused(m)
                    | lince_content::bus::SaveOutcome::Failed(m) => m,
                };
                w.set(status, m);
            });
        }
        Some(Err(e)) => w.set(status, e),
        None => w.set(
            status,
            Arc::from("The attachment is unavailable or still syncing."),
        ),
    }
    w.cancel_fetch(fetch);
}

fn tool_status<'a>(w: &mut World, s: &St, v: &'a J) -> &'a str {
    let asking = if s.single
        && let Some(conversation) = v["conversation"].as_str()
        && let Some(speaker) = v["speaker"].as_str()
        && let Some(grants) = w.ext::<lince_component_hosts::FioteGrants>()
    {
        (grants.pending)(w, s.item)
            .iter()
            .any(|(thread, who)| thread == conversation && who == speaker)
    } else {
        false
    };
    match v["status"].as_str().unwrap_or("working") {
        "in_progress" if asking => "Waiting for access",
        "in_progress" | "working" => "Working…",
        "completed" => "Done",
        "declined" => "Declined",
        "failed" => "Failed",
        "interrupted" => "Stopped",
        state => state,
    }
}

fn collapsed_status(w: &mut World, parent: NodeIdx, st: &Rc<St>, ids: &[RecordId]) {
    close_transcripts(w, st, ids);
    let mut latest = None;
    for &id in ids {
        if let Ok(step) = serde_json::from_str::<J>(&st.text(w, id, st.f.tool)) {
            let label = tool_status(w, st, &step);
            if label != "Done" && label != "done" {
                kit::label(
                    w,
                    parent,
                    kit::SMALL,
                    if label == "Failed" {
                        kit::DANGER
                    } else {
                        kit::MUTED
                    },
                    label,
                );
            }
            if let Some(canvas) = step["on_canvas"].as_str() {
                latest = Some(canvas.to_owned());
            }
        }
    }
    if let Some(canvas) = latest {
        kit::label(w, parent, kit::SMALL, kit::MUTED, &canvas);
    }
}

fn tool(w: &mut World, row: NodeIdx, r: RecordId, st: &Rc<St>, in_steps: bool) {
    let slot = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        let text = s.text(w, r, s.f.tool);
        let Some(thread) = s.ids(w, r, s.f.transcript).first().copied() else {
            return;
        };
        let v: J = serde_json::from_str(&text).unwrap_or(J::Null);
        let status = tool_status(w, &s, &v);
        let preview = v["preview"].as_str().unwrap_or("");
        let controls = if s.single {
            let line = w.node(
                slot,
                NodeKind::Box,
                LayoutStyle::wrap()
                    .w(Sizing::Fill(1.0))
                    .gaps(8.0, 2.0)
                    .align(Align::Start, Align::Centre),
                Visual::NONE,
            );
            if w.get(s.editing) != Some(r) {
                let title = s.text(w, r, s.f.body);
                let shown = if in_steps {
                    &*title
                } else {
                    v["on_canvas"].as_str().unwrap_or(&title)
                };
                let shown = match shown {
                    "run_command" => "Run a command",
                    "read_file" => "Read a file",
                    "list_directory" => "List files",
                    "create_file" => "Create a file",
                    "write_file" => "Write a file",
                    "edit_file" => "Edit a file",
                    other => other,
                };
                kit::label(w, line, kit::SMALL, kit::MUTED, shown);
            }
            let colour = if status == "Failed" {
                kit::DANGER
            } else {
                kit::MUTED
            };
            kit::label(w, line, kit::SMALL, colour, status);
            if preview.is_empty() && v["has_diff"] != true {
                return;
            }
            line
        } else {
            kit::label(
                w,
                slot,
                kit::SMALL,
                kit::INK,
                &format!("{status}\n{preview}"),
            );
            slot
        };
        let caption = if v["has_diff"] == J::Bool(true) {
            "Show / hide tool output and diff"
        } else {
            "Show / hide tool transcript"
        };
        let s2 = s.clone();
        let toggle = w.node(
            controls,
            NodeKind::Box,
            LayoutStyle::row()
                .min_w(look::MIN_TARGET)
                .min_h(look::MIN_TARGET)
                .align(Align::Centre, Align::Centre),
            Visual::NONE,
        );
        look::make_button(w, toggle, Some(caption.into()), move |w| {
            toggle_transcript(w, &s2, r, thread)
        });
        w.rows.handlers.entry(toggle).or_default().tooltip = Some(caption.into());
        let body = w.node(
            slot,
            NodeKind::Scroll,
            LayoutStyle {
                max: [f32::INFINITY, 260.0],
                ..LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .gap(2.0)
                    .scroll_y()
            },
            Visual::NONE,
        );
        let s3 = s.clone();
        let preview = preview.to_owned();
        w.effect(move |w| {
            let open = w.get(s3.transcripts).into_iter().find(|x| x.0 == r);
            lince_controls::icon::chevron(w, toggle, open.is_some(), look::MUTED);
            w.semantics(
                toggle,
                Semantics {
                    role: Role::Button,
                    name: Some(caption.into()),
                    expanded: Some(open.is_some()),
                    ..Default::default()
                },
            );
            let Some((_, thread, sub)) = open else { return };
            let inner = w.node(
                body,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .pad_xy(10., 6.)
                    .gap(4.),
                Visual {
                    fill: TRANSCRIPT_SHADE,
                    radius: look::RADIUS,
                    ..Visual::NONE
                },
            );
            if s3.single && !preview.is_empty() {
                let label = kit::label(w, inner, kit::SMALL, kit::INK, &preview);
                copyable_output(w, label);
            }
            transcript(w, inner, thread, sub, &s3);
        });
    });
}

fn close_transcripts(w: &mut World, st: &St, ids: &[RecordId]) {
    let Some(mut opened) = w.peek(st.transcripts).filter(|v| !v.is_empty()) else {
        return;
    };
    let before = opened.len();
    opened.retain(|(id, _, sub)| {
        if ids.contains(id) {
            unsubscribe(w, *sub);
            false
        } else {
            true
        }
    });
    if opened.len() != before {
        w.set(st.transcripts, opened);
    }
}

fn toggle_transcript(w: &mut World, st: &Rc<St>, r: RecordId, thread: RecordId) {
    let mut open = w.peek(st.transcripts).unwrap_or_default();
    if let Some(i) = open.iter().position(|x| x.0 == r) {
        let (_, _, sub) = open.remove(i);
        unsubscribe(w, sub);
    } else {
        let sub: SubId = w.own_sub();
        let fields: Vec<FieldId> = st.f.body.into_iter().collect();
        w.subscribe(
            sub,
            super::messages_query(thread),
            SubDemand {
                live: true,
                window: 0..TRANSCRIPT,
                fields: fields.into(),
                keys_only: false,
            },
        );
        open.push((r, thread, sub));
    }
    w.set(st.transcripts, open);
}

fn transcript(w: &mut World, body: NodeIdx, thread: RecordId, sub: SubId, st: &Rc<St>) {
    let s = st.clone();
    let status = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    w.effect(move |w| {
        let keys = w.sub_keys(sub);
        let Some(state) = w.store.subs.get(&sub) else {
            kit::label(
                w,
                status,
                kit::STATUS,
                kit::INK,
                "Transcript deleted or unavailable.",
            );
            return;
        };
        let m = if state.closed.is_some() {
            "Transcript deleted or unavailable."
        } else if state.rev == 0 {
            "Loading transcript…"
        } else if keys.is_empty() {
            "No output received yet."
        } else if state.total > TRANSCRIPT {
            "Showing the latest 256 transcript entries. Older entries remain in the thread."
        } else {
            ""
        };
        if !m.is_empty() {
            let l = kit::label(w, status, kit::STATUS, kit::INK, m);
            w.semantics(
                l,
                Semantics {
                    role: Role::Label,
                    name: Some("Transcript status".into()),
                    value: Some(m.into()),
                    live: Some(Live::Polite),
                    ..Default::default()
                },
            );
        }
    });
    let entries = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    let s2 = s.clone();
    kit::keyed(
        w,
        entries,
        move |w| {
            let mut keys = w.sub_keys(sub);
            keys.truncate(TRANSCRIPT as usize);
            keys.reverse();
            keys
        },
        move |w, parent, key| {
            let rec = w
                .store
                .subs
                .get(&sub)
                .and_then(|x| x.records.get(&key).copied())
                .unwrap_or(key);
            let s3 = s2.clone();
            let n = w.bound_label(
                parent,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                kit::text(kit::STATUS, kit::INK),
                move |w| s3.text(w, rec, s3.f.body),
            );
            copyable_output(w, n);
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            n
        },
    );
    let s4 = s.clone();
    kit::button(w, body, "Delete transcript thread", move |w| {
        w.set(s4.confirm, Some(thread))
    });
}
