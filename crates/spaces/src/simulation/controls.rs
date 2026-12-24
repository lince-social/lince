use super::{Answer, Command, Draft, Evidence, Folder, Operation as Op, PREFIX, Types};
use lince_content::{
    bus::MutationId,
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind, Role, Semantics},
    runs::RunState,
    style::{LayoutStyle, Sizing, Visual},
    vocab::{FileMode, FileScope, ItemId},
    world::{Builder, FieldBinding, ShellEvent, World},
};
use lince_controls::look;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

#[derive(Clone, Copy)]
enum Pick {
    Source,
    Output,
    Run,
}
pub struct Castle {
    pub(super) item: ItemId,
    pub(super) draft: RefCell<Draft>,
    pub(super) answer: RefCell<Arc<Answer>>,
    pub(super) frozen: RefCell<Option<Arc<Answer>>>,
    reported: Cell<Option<(MutationId, u64)>>,
    stop_requested: Cell<Option<MutationId>>,
    job: Signal<Option<MutationId>>,
    starting: Cell<Option<Op>>,
    pub(super) note: Signal<Arc<str>>,
    pub(super) editor: Cell<Option<NodeIdx>>,
    pub(super) version: Signal<u64>,
    pick: Cell<Option<Pick>>,
    pub(super) types: Types,
    /// The old checks form (`checks_ui::Form`), and a number that moves when its choices do.
    pub(super) form: RefCell<super::sections::CheckForm>,
    pub(super) form_rev: Signal<u64>,
    /// "Record changes" open (the old section started closed).
    pub(super) records_open: Signal<bool>,
    /// The old Record changes form, and a number that moves when its choices do.
    pub(super) record_form: RefCell<super::records::RecordForm>,
    pub(super) record_rev: Signal<u64>,
}
impl Castle {
    pub fn new(w: &mut World, item: ItemId, draft: Draft, types: Types) -> Rc<Self> {
        Rc::new(Self {
            item,
            draft: RefCell::new(draft),
            answer: Default::default(),
            frozen: Default::default(),
            reported: Cell::new(None),
            stop_requested: Cell::new(None),
            job: w.signal(None),
            starting: Cell::new(None),
            note: w.signal("Press Run or Next event to begin".into()),
            editor: Cell::new(None),
            version: w.signal(0),
            pick: Cell::new(None),
            types,
            form: Default::default(),
            form_rev: w.signal(0),
            records_open: w.signal(false),
            record_form: Default::default(),
            record_rev: w.signal(0),
        })
    }
    pub fn snapshot(&self) -> String {
        serde_json::to_string(&*self.draft.borrow()).unwrap_or_default()
    }
    pub(super) fn changed(&self, w: &mut World) {
        let next = w.peek(self.version).unwrap_or_default().wrapping_add(1);
        w.set(self.version, next);
    }
    pub(super) fn set_source(&self, w: &mut World, text: String) {
        if let Some(e) = self.editor.get() {
            w.set_field_text(e, &text);
        }
        self.draft.borrow_mut().scenario = text;
        self.changed(w);
    }
    pub(super) fn edit(
        &self,
        w: &mut World,
        update: impl FnOnce(&mut Value) -> Result<(), String>,
    ) {
        self.apply(w, update);
    }
    pub(super) fn apply(
        &self,
        w: &mut World,
        update: impl FnOnce(&mut Value) -> Result<(), String>,
    ) -> bool {
        let result: Result<(), String> = (|| {
            let mut v: Value =
                serde_json::from_str(&self.draft.borrow().scenario).map_err(|e| e.to_string())?;
            update(&mut v)?;
            (self.types.validate)(&v)?;
            let raw = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
            if raw.len() > 1024 * 1024 {
                return Err("Simulation setup exceeds one MiB".into());
            }
            self.set_source(w, raw);
            Ok(())
        })();
        let accepted = result.is_ok();
        w.set(
            self.note,
            result
                .err()
                .unwrap_or_else(|| "Draft updated".into())
                .into(),
        );
        accepted
    }
    pub(super) fn field(
        &self,
        w: &mut World,
        parent: NodeIdx,
        name: &str,
        initial: &str,
        max: usize,
    ) -> NodeIdx {
        crate::parts::field(w, parent, name, initial, max)
    }
    /// The Castle as it was: its title, the presets, the setup's fields and actions, the
    /// scenario, its checks, Record changes and limits, the run's controls, the transfer
    /// assumptions, the status, the evidence and what can be shared, one scrolling page.
    pub fn builder(self: &Rc<Self>) -> Builder {
        let castle = self.clone();
        Rc::new(move |w, _, root| {
            let p = &castle;
            let body = w.node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .scroll_y()
                    .gap(8.)
                    .pad(12.),
                Visual {
                    fill: look::PANEL,
                    ..Visual::NONE
                },
            );
            look::label(w, body, 22., look::INK, "Simulation");
            let row = Self::row(w, body);
            let form = w.signal(0u64);
            for (i, label) in [
                "Daily Karma",
                "Four Organs",
                "Two Organs",
                "Transfer",
                "Current database",
            ]
            .iter()
            .enumerate()
            {
                let p = p.clone();
                Self::button(w, row, label, move |w| {
                    if w.peek(p.job).flatten().is_some() {
                        w.set(
                            p.note,
                            "Stop the current run before replacing its setup".into(),
                        );
                        return;
                    }
                    let mut draft = (p.types.preset)(i);
                    draft.output = p.draft.borrow().output.clone();
                    p.draft.replace(draft);
                    p.answer.replace(Default::default());
                    p.frozen.take();
                    let v = w.peek(form).unwrap_or_default();
                    w.set(form, v.wrapping_add(1));
                    p.changed(w);
                    w.set(p.note, "Scenario prepared".into());
                });
            }
            let mut columns = Vec::new();
            for slot in [
                Some((Pick::Source, "Seed and case folder")),
                None,
                Some((Pick::Output, "Save runs in")),
                Some((Pick::Run, "Saved run")),
                None,
            ] {
                let Some((pick, label)) = slot else {
                    columns.push(w.node(
                        body,
                        NodeKind::Box,
                        LayoutStyle::column().w(Sizing::Fill(1.)).gap(8.),
                        Visual::NONE,
                    ));
                    continue;
                };
                let line = Self::row(w, body);
                look::label(w, line, crate::parts::CAPTION, look::INK, label);
                let p = p.clone();
                let c = p.clone();
                let b = w.node(
                    line,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fixed(420.))
                        .pad_xy(LINE_PAD, 0.),
                    Self::editor_visual(),
                );
                w.bound_label(
                    b,
                    LayoutStyle::default(),
                    look::text(EDITOR_TEXT, look::INK),
                    move |w| {
                        w.get(c.version);
                        let d = c.draft.borrow();
                        let folder = match pick {
                            Pick::Source => Some(&d.source),
                            Pick::Output => Some(&d.output),
                            Pick::Run => d.run.as_ref(),
                        };
                        match folder {
                            None => "None chosen".into(),
                            Some(Folder::Private) => "Private (this Cell)".into(),
                            Some(Folder::Grant(g)) => {
                                g.rsplit('/').next().unwrap_or(g).to_owned().into()
                            }
                            Some(Folder::WithinOutput(f)) => f.as_str().into(),
                        }
                    },
                );
                look::make_button(w, b, Some(label.into()), move |w| {
                    p.pick.set(Some(pick));
                    let mode = if matches!(pick, Pick::Run) {
                        FileMode::Read
                    } else {
                        FileMode::ReadWrite
                    };
                    w.pick_file(p.item, mode, FileScope::Folder, false);
                });
            }
            let (cell, rest) = (columns[0], columns[1]);
            let c = p.clone();
            w.effect(move |w| {
                w.get(form);
                w.untrack(|w| c.inputs(w, cell, rest));
            });
            let c = p.clone();
            w.on_shell(Rc::new(move |w, event| match event {
                ShellEvent::FileGranted { item, grants } if *item == c.item => {
                    if let (Some(pick), Some(g)) = (c.pick.take(), grants.first()) {
                        let choice = Folder::Grant(g.source.to_string());
                        let mut d = c.draft.borrow_mut();
                        match pick {
                            Pick::Source => d.source = choice,
                            Pick::Run => {
                                d.run = Some(choice);
                                c.frozen.take();
                            }
                            Pick::Output => {
                                if matches!(d.source, Folder::WithinOutput(_)) {
                                    d.source = Folder::Private;
                                }
                                d.run = None;
                                d.output = choice;
                                c.frozen.take();
                            }
                        }
                        drop(d);
                        c.changed(w);
                        w.set(c.note, format!("Selected {}", g.name).into());
                    }
                }
                ShellEvent::FileRefused { item, reason }
                    if *item == c.item && c.pick.take().is_some() =>
                {
                    w.set(c.note, reason.clone().into())
                }
                _ => (),
            }));
            p.buttons(
                w,
                body,
                &[
                    ("Use Lingua seed", Op::Lingua),
                    ("Check setup", Op::Validate),
                    ("Save case", Op::SaveCase),
                    ("Run case folder", Op::Cases),
                    ("Resume search", Op::Search),
                    ("Compare with baseline", Op::Compare),
                ],
            );
            look::label(
                w,
                body,
                look::BODY,
                look::INK,
                "Cells, seeds, events, checks and limits",
            );
            let scenario = w.node(
                body,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.)),
                Visual::NONE,
            );
            let c = p.clone();
            w.effect(move |w| {
                w.get(form);
                w.untrack(|w| c.scenario(w, scenario));
            });
            p.section(w, body, 1);
            p.section(w, body, 2);
            p.section(w, body, 3);
            p.buttons(
                w,
                body,
                &[
                    ("Run / Resume", Op::Run),
                    ("Pause", Op::Pause),
                    ("Next event", Op::Step),
                    ("Run through", Op::Through),
                    ("Stop", Op::Stop),
                    ("Replay", Op::Replay),
                    ("Inspect", Op::Inspect),
                    ("Inspect other comparison run", Op::InspectOther),
                    ("Reduce failure", Op::Reduce),
                ],
            );
            p.section(w, body, 4);
            let c = p.clone();
            let status = w.bound_label(
                body,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(crate::parts::CAPTION, look::INK),
                move |w| {
                    w.get(c.job)
                        .and_then(|id| w.run_state(id))
                        .and_then(|s| s.progress().and_then(|p| p.note.clone()))
                        .unwrap_or_else(|| w.get(c.note))
                },
            );
            w.semantics(
                status,
                Semantics {
                    role: Role::Label,
                    name: Some("Simulation".into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
            p.evidence(w, body);
            p.section(w, body, 5);
            let c = p.clone();
            w.on_cleanup(move |w| {
                c.editor.set(None);
                c.pick.take();
                if let Some(id) = w.peek(c.job).flatten() {
                    w.set(c.job, None);
                    w.forget_run(id);
                }
            });
        })
    }
    /// An editor's look: the accent border, no fill, square.
    pub(super) fn editor_visual() -> Visual {
        Visual {
            fill: 0,
            border: look::EDGE,
            border_colour: look::ACCENT,
            radius: 0.,
            shadow: None,
        }
    }
    /// A wrapping row of the Castle: 6 between its buttons and its lines.
    pub(super) fn row(w: &mut World, parent: NodeIdx) -> NodeIdx {
        w.node(
            parent,
            NodeKind::Box,
            LayoutStyle::wrap().w(Sizing::Fill(1.)).gaps(6., 6.).align(
                lince_content::style::Align::Start,
                lince_content::style::Align::Centre,
            ),
            Visual::NONE,
        )
    }
    /// A Castle button: the panels' button, 4 high padding.
    pub(super) fn button(
        w: &mut World,
        parent: NodeIdx,
        label: &str,
        f: impl Fn(&mut World) + 'static,
    ) -> NodeIdx {
        crate::parts::castle_button(w, parent, label, f)
    }
    /// The scenario's editor: 280 high, scrolling, shown at its end at first as the old one (its
    /// editor showed the end of what it was given).
    fn scenario(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        let text = self.draft.borrow().scenario.clone();
        let frame = w.node(
            parent,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fixed(280.))
                .scroll_y(),
            Self::editor_visual(),
        );
        let scenario = w.field(
            frame,
            LayoutStyle::default().w(Sizing::Fill(1.)).pad(6.),
            Visual::NONE,
            look::text(EDITOR_TEXT, look::INK),
            FieldBinding::Local,
            true,
        );
        w.semantics(
            scenario,
            Semantics {
                role: Role::TextInput,
                name: Some("Cells, seeds, events, checks and limits".into()),
                ..Default::default()
            },
        );
        if let Some(field) = w.fields.get_mut(&scenario) {
            field.field.max_chars = 1024 * 1024;
        }
        w.set_field_text(scenario, &text);
        w.scroll_stick_end(frame, true);
        w.after(SETTLE_NS, move |w| w.scroll_stick_end(frame, false));
        self.editor.set(Some(scenario));
        let c = self.clone();
        w.effect(move |w| {
            if let Some((text, _)) = w.field_value(scenario) {
                let mut d = c.draft.borrow_mut();
                if d.scenario != &*text {
                    d.scenario = text.to_string();
                    drop(d);
                    c.changed(w);
                }
            }
        });
    }
    /// The setup's own fields, each a caption beside a 420 wide input ("Record UID or slug" is in
    /// Record changes and the saved check set in the checks form, as the old ones).
    fn inputs(self: &Rc<Self>, w: &mut World, cell: NodeIdx, rest: NodeIdx) {
        let d = self.draft.borrow().clone();
        let fields = [
            ("Seed Cell", &d.selected_cell),
            ("Search cases", &d.count),
            (
                "Run through (UTC date, timestamp or milliseconds)",
                &d.through,
            ),
        ]
        .map(|(name, value)| {
            let line = Self::row(w, if name == "Seed Cell" { cell } else { rest });
            look::label(w, line, crate::parts::CAPTION, look::INK, name);
            let f = w.field(
                line,
                LayoutStyle::default()
                    .w(Sizing::Fixed(420.))
                    .pad_xy(LINE_PAD, 0.),
                Self::editor_visual(),
                look::text(EDITOR_TEXT, look::INK),
                FieldBinding::Local,
                false,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some(name.into()),
                    ..Default::default()
                },
            );
            if let Some(field) = w.fields.get_mut(&f) {
                field.field.max_chars = 4096;
            }
            if !value.is_empty() {
                w.set_field_text(f, value);
            }
            f
        });
        let c = self.clone();
        w.effect(move |w| {
            let [cell, count, through] = fields.map(|f| {
                w.field_value(f)
                    .map(|(v, _)| v.to_string())
                    .unwrap_or_default()
            });
            let mut d = c.draft.borrow_mut();
            d.selected_cell = cell;
            d.count = count;
            d.through = through;
        });
    }
    /// A captioned one-line editor of the Castle kept in step with the draft or the checks form:
    /// the caption (`caption` px) beside an editor `width` wide, 16 px text, both
    /// in row `line` (the old editors flowed in their row, caption after editor after caption).
    pub(super) fn line_editor(
        self: &Rc<Self>,
        w: &mut World,
        line: NodeIdx,
        name: &str,
        caption: f32,
        width: f32,
        value: &str,
        max: usize,
        keep: impl Fn(&Rc<Self>, String) + 'static,
    ) -> NodeIdx {
        look::label(w, line, caption, look::INK, name);
        let f = w.field(
            line,
            LayoutStyle::default()
                .w(Sizing::Fixed(width))
                .pad_xy(LINE_PAD, 0.),
            Self::editor_visual(),
            look::text(EDITOR_TEXT, look::INK),
            FieldBinding::Local,
            false,
        );
        w.semantics(
            f,
            Semantics {
                role: Role::TextInput,
                name: Some(name.into()),
                ..Default::default()
            },
        );
        if let Some(field) = w.fields.get_mut(&f) {
            field.field.max_chars = max;
        }
        if !value.is_empty() {
            w.set_field_text(f, value);
        }
        let c = self.clone();
        w.effect(move |w| {
            let text = w
                .field_value(f)
                .map(|(v, _)| v.to_string())
                .unwrap_or_default();
            keep(&c, text);
        });
        f
    }
    pub(super) fn buttons(self: &Rc<Self>, w: &mut World, parent: NodeIdx, ops: &[(&str, Op)]) {
        let row = Self::row(w, parent);
        for &(label, op) in ops {
            let c = self.clone();
            Self::button(w, row, label, move |w| c.issue(w, op));
        }
    }
    fn acknowledge_step(&self, w: &mut World, id: MutationId, steps: u64) {
        if steps > 0 && self.reported.get() != Some((id, steps)) {
            self.reported.set(Some((id, steps)));
            w.report_operation(self.item, "step a simulation");
        }
    }
    pub fn active(&self, w: &World) -> Option<MutationId> {
        w.peek(self.job).flatten()
    }

    /// Resolve an operation against this Castle's own settings and active run.
    /// Callers can pin the result without storing its private draft.
    pub fn command(&self, w: &World, op: Op) -> Result<Command, String> {
        let draft = self.draft.borrow();
        match self.active(w) {
            Some(id) if matches!(op, Op::Run | Op::Pause | Op::Step | Op::Through | Op::Stop) => {
                if !matches!(self.starting.get(), Some(Op::Run | Op::Step | Op::Through)) {
                    return Err("Finish the active job first".into());
                }
                Ok(Command::Control { id, operation: op, through: draft.through.clone() })
            }
            Some(_) => Err("Finish the active job first".into()),
            None if matches!(op, Op::Pause | Op::Stop) => Err("No simulation is running".into()),
            None => Ok(Command::Start { draft: draft.clone(), operation: op }),
        }
    }

    pub fn review(&self, w: &World, command: &Command) -> Result<(), String> {
        match command {
            Command::Observe { records } => {
                let proposal: Value = serde_json::from_str(&self.draft.borrow().scenario)
                    .map_err(|_| "Review the captured Records first")?;
                let selected = proposal["proposal"]["records"].as_array().ok_or("No captured Records")?;
                if !(1..=32).contains(&records.len()) || selected.len() != records.len()
                    || selected.iter().zip(records).any(|(row,(uid, revision))|
                        *revision < 1 || row["uid"] != uid.as_str() || row["revision"].as_i64() != Some(*revision))
                {
                    return Err("Observe only this Castle's captured Record revisions".into());
                }
            }
            Command::Start { draft, operation } => {
                if self.active(w).is_some() || matches!(operation, Op::Pause | Op::Stop)
                    || *draft != *self.draft.borrow()
                {
                    return Err("Review the current idle Castle before starting".into());
                }
                if matches!(operation, Op::Replay | Op::Inspect | Op::InspectOther | Op::Reduce)
                    && draft.run.is_none()
                {
                    return Err("Choose a saved run first".into());
                }
                if *operation == Op::Through { (self.types.instant)(&draft.through)?; }
                if *operation == Op::SaveCase && draft.current_database {
                    return Err("Run the current database setup to retain its snapshot".into());
                }
            }
            Command::Control { id, operation, through } => {
                if !matches!(self.command(w, *operation)?, Command::Control { id: live, through: ref date, .. }
                    if live == *id && date == through)
                {
                    return Err("The running simulation or selected time changed".into());
                }
                if *operation == Op::Through { (self.types.instant)(through)?; }
            }
        }
        Ok(())
    }

    pub(super) fn issue(self: &Rc<Self>, w: &mut World, op: Op) {
        if let Err(reason) = self.command(w, op).and_then(|cmd| self.submit(w, &cmd)) {
            w.set(self.note, reason.into());
        }
    }

    /// Enqueue through the same adapter as the panel. A MutationId acknowledges
    /// the request. Only the adapter's later answer can confirm an outcome.
    pub fn submit(self: &Rc<Self>, w: &mut World, command: &Command) -> Result<MutationId, String> {
        self.review(w, command)?;
        let body = serde_json::to_string(command).map_err(|e| e.to_string())?;
        if body.len() > 3 * 1024 * 1024 { return Err("Simulation setup is too large".into()); }
        let (active, op, before) = match command {
            Command::Start { draft, operation } => (None, *operation, draft.scenario.clone()),
            Command::Control { id, operation, .. } => (Some(*id), *operation, String::new()),
            Command::Observe { .. } => return Ok(w.run(Some(self.item), None, &format!("{PREFIX}{body}"))),
        };
        if op == Op::Stop {
            self.stop_requested.set(active);
        }
        let id = w.run(Some(self.item), None, &format!("{PREFIX}{body}"));
        if active.is_none() {
            self.starting.set(Some(op));
            w.set(self.job, Some(id));
        }
        let c = self.clone();
        w.on_run_end(id, move |w, state| {
            let answer = state.reply().and_then(|r| r.get::<Arc<Answer>>());
            if active.is_none() && w.peek(c.job).flatten() == Some(id) {
                c.starting.set(None);
                w.set(c.job, None);
                if let Some(a) = answer {
                    if c.draft.borrow().scenario == before {
                        let mut d = c.draft.borrow_mut();
                        if let Some(run) = &a.selected_run {
                            d.run = Some(run.clone());
                        }
                        if let Some(source) = &a.sources {
                            d.source = source.clone();
                            d.current_database = false;
                        }
                        if let Some(set) = &a.saved_set {
                            d.saved_set = Some(set.clone());
                        }
                        drop(d);
                        if let Some(s) = &a.scenario {
                            c.set_source(w, s.clone());
                        }
                        if op == Op::Lingua {
                            c.draft.borrow_mut().current_database = false;
                        }
                        if op == Op::LoadChecks
                            && let Some(set) = &a.saved_set
                        {
                            c.edit(w, |v| {
                                v["checks"] = set["checks"].clone();
                                Ok(())
                            });
                        }
                    }
                    if matches!(op, Op::Run | Op::Through | Op::Step) {
                        c.acknowledge_step(w, id, a.single_steps);
                    }
                    if c.stop_requested.get() == Some(id) && a.stopped {
                        c.stop_requested.set(None);
                        w.report_operation(c.item, "stop a simulation");
                    }
                    if a.completed_scenario.is_some() {
                        c.frozen.replace(Some(a.clone()));
                    }
                    c.answer.replace(a.clone());
                    c.changed(w);
                    w.set(c.note, a.status.as_str().into());
                }
            }
            if let RunState::Failed(error) = state {
                w.set(c.note, error.clone());
            }
            w.forget_run(id);
        });
        Ok(id)
    }
    /// The evidence's pages (with the page buttons in the same row) and the page shown.
    fn evidence(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        let section = w.signal(Evidence::Result);
        let offset = w.signal(0usize);
        let total = w.signal(1usize);
        let row = Self::row(w, parent);
        for (label, kind) in [
            ("Result", Evidence::Result),
            ("Rule cycles", Evidence::Cycles),
            ("Changes", Evidence::Events),
            ("Quantity timeline", Evidence::Timeline),
            ("Failures", Evidence::Findings),
            ("Captured Records", Evidence::Records),
            ("Saved scenario", Evidence::Scenario),
        ] {
            Self::button(w, row, label, move |w| {
                w.set(section, kind);
                w.set(offset, 0);
            });
        }
        Self::button(w, row, "Previous page", move |w| {
            let o = w.get(offset);
            w.set(offset, o.saturating_sub(1));
        });
        Self::button(w, row, "Next page", move |w| {
            let o = w.get(offset);
            if o + 1 < w.get(total) {
                w.set(offset, o + 1);
            }
        });
        let place = w.node(
            parent,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.)).gap(4.),
            Visual::NONE,
        );
        let text = move |w: &mut World, s: &str| {
            look::paragraph(w, place, crate::parts::CAPTION, look::INK, s);
        };
        let c = self.clone();
        w.effect(move |w| {
            w.get(c.version);
            let section = w.get(section);
            let index = w.get(offset);
            let active = w.get(c.job);
            let live = active.and_then(|id| w.run_state(id)).and_then(|s| {
                s.progress()?
                    .partial
                    .as_ref()?
                    .get::<Arc<Answer>>()
                    .cloned()
            });
            w.untrack(|w| {
                if let Some(a) = live {
                    if let Some(id) = active {
                        c.acknowledge_step(w, id, a.single_steps);
                    }
                    text(w, &a.evidence);
                    return;
                }
                let answer = c.answer.borrow();
                let Some(pages) = &answer.pages else {
                    text(
                        w,
                        if answer.evidence.is_empty() {
                            "Run evidence will appear here."
                        } else {
                            &answer.evidence
                        },
                    );
                    return;
                };
                let (count, content) = pages.page(section, index);
                let shown = index.min(count.saturating_sub(1));
                w.set(total, count.max(1));
                text(w, &format!("Page {} of {count}", shown + 1));
                text(w, &content);
            });
        });
    }
    pub fn limits(&self, token: u64) -> Arc<str> {
        let data=serde_json::from_str::<Value>(&self.draft.borrow().scenario).ok().and_then(|s|{
            let span=s["end_ms"].as_i64()?.checked_sub(s["start_ms"].as_i64()?)?;
            Some(json!({"for":token,"span_ms":span,"evaluations":s["limits"]["rule_evaluations"],"wall_ms":s["limits"]["wall_time_ms"],
                "checks":s["checks"],"checks_start_ms":s["start_ms"],"checking":s["checking"],"steps":s["limits"]["steps"],"evidence_bytes":s["limits"]["evidence_bytes"]}))
        }).unwrap_or_else(||json!({"for":token,"error":"Correct this Simulation Castle’s scenario first"}));
        data.to_string().into()
    }
}

/// The Castle's editors' text: the one-line editor's 16 px under 13 px captions (the old drew
/// them in the multi-line editor's 22 px, a known old bug: the owner's choice of 2 December 2026).
pub(super) const EDITOR_TEXT: f32 = look::INPUT;
/// The old one-line editor's room beside its text: across only, its box the text's line.
pub(super) const LINE_PAD: f32 = 2.0;
/// How long the scenario is held at its end after it is built, while its rows are laid out.
const SETTLE_NS: u64 = 500_000_000;
