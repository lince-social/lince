//! The Record, saved-place and live-location visibility editor.
pub mod model;

use lince_content::bus::MutationId;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look;
use model::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Default)]
struct Number {
    text: RefCell<String>,
    input: Cell<Option<NodeIdx>>,
}

impl Number {
    fn new(n: Option<u32>) -> Self {
        Self {
            text: RefCell::new(n.map(|n| n.to_string()).unwrap_or_default()),
            ..Self::default()
        }
    }

    fn value(&self, w: &World, error: &str) -> Result<Option<u32>, String> {
        let kept = self.text.borrow();
        let s = self
            .input
            .get()
            .and_then(|n| w.field_text(n))
            .unwrap_or(&kept)
            .trim();
        if s.is_empty() {
            Ok(None)
        } else {
            s.parse().map(Some).map_err(|_| error.to_owned())
        }
    }

    fn show(self: &Rc<Self>, w: &mut World, parent: NodeIdx, label: &str) {
        look::label(w, parent, TEXT, look::INK, label);
        let n = look::input(
            w,
            parent,
            LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
            label,
            &self.text.borrow(),
            32,
        );
        w.set_visual(
            n,
            lince_content::style::Visual {
                fill: 0,
                border: look::EDGE,
                border_colour: look::ACCENT,
                radius: 0.0,
                shadow: None,
            },
        );
        self.input.set(Some(n));
        let this = self.clone();
        w.on_cleanup(move |w| {
            if this.input.get() == Some(n) {
                if let Some(s) = w.field_text(n) {
                    this.text.replace(s.to_owned());
                }
                this.input.set(None);
            }
        });
    }
}

struct Draft {
    organs: RefCell<Vec<String>>,
    persons: RefCell<Vec<String>>,
    lower: Rc<Number>,
    upper: Rc<Number>,
    radius: Rc<Number>,
    lower_inclusive: Cell<bool>,
    upper_inclusive: Cell<bool>,
}

impl Draft {
    fn from_condition(c: &Condition) -> Rc<Self> {
        Rc::new(Self {
            organs: RefCell::new(c.organs.clone()),
            persons: RefCell::new(c.persons.clone()),
            lower: Rc::new(Number::new(c.lower.map(|b| b.value))),
            upper: Rc::new(Number::new(c.upper.map(|b| b.value))),
            lower_inclusive: Cell::new(c.lower.is_none_or(|b| b.inclusive)),
            upper_inclusive: Cell::new(c.upper.is_none_or(|b| b.inclusive)),
            radius: Rc::new(Number::new(c.radius_metres)),
        })
    }

    fn condition(&self, w: &World) -> Result<Condition, String> {
        let bound = |n: &Number, inclusive| {
            n.value(
                w,
                "Proximity bounds must be whole numbers from 0 to 4294967295",
            )
            .map(|v| v.map(|value| Bound { value, inclusive }))
        };
        Ok(Condition {
            organs: self.organs.borrow().clone(),
            persons: self.persons.borrow().clone(),
            lower: bound(&self.lower, self.lower_inclusive.get())?,
            upper: bound(&self.upper, self.upper_inclusive.get())?,
            radius_metres: self
                .radius
                .value(w, "Area radius must be a whole number of metres")?,
        })
    }
}

pub struct Editor {
    item: ItemId,
    target: RefCell<Target>,
    context: RefCell<Option<Arc<Context>>>,
    rules: [RefCell<Vec<Rc<Draft>>>; 2],
    choosing_record: Cell<bool>,
    record_page: Rc<Cell<usize>>,
    principal_page: Rc<Cell<usize>>,
    choosing_principals: Cell<Option<(usize, usize)>>,
    credits: Cell<bool>,
    requested: Cell<bool>,
    pending: Cell<Option<MutationId>>,
    redraw: Signal<()>,
    status: Signal<Arc<str>>,
    preview: Preview,
    preview_lines: Signal<Arc<str>>,
}

impl Editor {
    pub fn new(w: &mut World, item: ItemId, target: Target, preview: Preview) -> Rc<Self> {
        Rc::new(Self {
            item,
            choosing_record: Cell::new(target.record_uid.is_empty()),
            record_page: Default::default(),
            principal_page: Default::default(),
            target: RefCell::new(target),
            context: Default::default(),
            rules: Default::default(),
            choosing_principals: Cell::new(None),
            credits: Cell::new(false),
            pending: Cell::new(None),
            requested: Cell::new(false),
            redraw: w.signal(()),
            status: w.signal("".into()),
            preview_lines: w.signal("".into()),
            preview,
        })
    }

    pub fn target(&self) -> Target {
        self.target.borrow().clone()
    }

    fn policy(&self, w: &World) -> Result<Policy, String> {
        let side = |i: usize| {
            self.rules[i]
                .borrow()
                .iter()
                .map(|r| r.condition(w))
                .collect::<Result<Vec<_>, _>>()
        };
        Ok(Policy {
            include: side(0)?,
            exclude: side(1)?,
        })
    }

    fn preview(&self, w: &mut World) {
        let context = self.context.borrow();
        let Some(ctx) = context.as_deref() else {
            return;
        };
        let text = self
            .policy(w)
            .and_then(|p| (self.preview)(ctx, &p))
            .map(|lines| lines.join("\n"))
            .unwrap_or_else(|e| e);
        w.set(self.preview_lines, text.into());
    }

    fn load(self: &Rc<Self>, w: &mut World, target: Target) {
        if self.target() != target {
            self.context.replace(None);
            for side in &self.rules {
                side.borrow_mut().clear();
            }
            w.set(self.preview_lines, "".into());
        }
        self.target.replace(target.clone());
        self.choosing_principals.set(None);
        self.request(
            w,
            Request::Context {
                record_uid: target.record_uid,
                data: target.data,
            },
        );
    }

    fn request(self: &Rc<Self>, w: &mut World, request: Request) {
        if self.pending.get().is_some() {
            return;
        }
        let spec = match serde_json::to_string(&request) {
            Ok(s) => format!("{PREFIX}{s}"),
            Err(e) => {
                w.set(self.status, e.to_string().into());
                return;
            }
        };
        let id = w.run(Some(self.item), None, &spec);
        self.pending.set(Some(id));
        w.set(self.status, "Waiting for visibility rules…".into());
        w.notify(self.redraw.id);
        let this = self.clone();
        w.on_run_end(id, move |w, state| {
            if this.pending.replace(None) != Some(id) || !w.rt.signal_alive(this.status.id) {
                return;
            }
            let status = match state.reply().and_then(|reply| reply.get::<Arc<Context>>()) {
                Some(ctx) => {
                    let ctx = ctx.clone();
                    this.target.replace(Target {
                        record_uid: ctx.record_uid.clone(),
                        data: ctx.data,
                    });
                    for (i, side) in this.rules.iter().enumerate() {
                        let saved = ctx.saved.as_ref().map(|s| {
                            if i == 0 {
                                &s.policy.include
                            } else {
                                &s.policy.exclude
                            }
                        });
                        side.replace(
                            saved
                                .into_iter()
                                .flatten()
                                .map(Draft::from_condition)
                                .collect(),
                        );
                    }
                    this.context.replace(Some(ctx));
                    this.preview(w);
                    "Saved rules loaded. Previously delivered data cannot be recalled.".into()
                }
                None => match state {
                    RunState::Failed(reason) => reason.clone(),
                    RunState::Stopped(_) => "Visibility request stopped".into(),
                    _ => "Unexpected visibility response".into(),
                },
            };
            w.set(this.status, status);
            w.notify(this.redraw.id);
        });
    }

    fn save(self: &Rc<Self>, w: &mut World) {
        let Some(ctx) = self
            .context
            .borrow()
            .clone()
            .filter(|ctx| !ctx.record_uid.is_empty())
        else {
            w.set(
                self.status,
                "Load this Record's visibility before saving".into(),
            );
            return;
        };
        match self.policy(w).and_then(|p| {
            (self.preview)(&ctx, &p)?;
            Ok(p)
        }) {
            Ok(policy) => self.request(
                w,
                Request::Save {
                    record_uid: ctx.record_uid.clone(),
                    data: ctx.data,
                    expected_revision: ctx.saved.as_ref().map_or(0, |s| s.revision),
                    policy,
                },
            ),
            Err(e) => {
                w.set(self.status, e.into());
            }
        }
    }

    pub fn builder(self: &Rc<Self>) -> Builder {
        let this = self.clone();
        Rc::new(move |w, _, parent| {
            let frame = crate::parts::sand_frame(w, parent, "Visibility Castle");
            let page = w.node(
                frame,
                NodeKind::Scroll,
                look::column_layout()
                    .h(Sizing::Fill(1.0))
                    .scroll_y()
                    .gap(8.0),
                Visual::NONE,
            );
            look::label(w, page, TEXT, look::INK, "Visibility");
            look::paragraph(
                w,
                page,
                TEXT,
                look::INK,
                "Any matching include allows access. Any matching exclusion denies it. Lower proximity means a closer Organ.",
            );
            if !this.requested.replace(true) {
                this.load(w, this.target());
            }
            let editor = this.clone();
            w.effect(move |w| {
                w.get(editor.redraw);
                w.untrack(|w| editor.draw(w, page));
            });
        })
    }

    fn button(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        label: &str,
        f: impl Fn(&Rc<Self>, &mut World) + 'static,
    ) {
        let editor = self.clone();
        button(w, parent, label, move |w| {
            if editor.pending.get().is_none() {
                f(&editor, w);
            }
        });
    }

    /// Mount at most one page of choices. The backend may return hundreds of contacts.
    fn choice_range(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        page: &Rc<Cell<usize>>,
        count: usize,
    ) -> std::ops::Range<usize> {
        const PER_PAGE: usize = 20;
        let last = count.saturating_sub(1) / PER_PAGE;
        let current = page.get().min(last);
        page.set(current);
        if last != 0 {
            let row = crate::parts::row(w, parent);
            for (label, next) in [
                ("Previous choices", current.checked_sub(1)),
                ("More choices", (current < last).then_some(current + 1)),
            ] {
                if let Some(next) = next {
                    let cursor = page.clone();
                    self.button(w, row, label, move |s, w| {
                        cursor.set(next);
                        w.notify(s.redraw.id);
                    });
                }
            }
            look::label(
                w,
                row,
                TEXT,
                look::INK,
                &format!("Page {} of {}", current + 1, last + 1),
            );
        }
        current * PER_PAGE..count.min((current + 1) * PER_PAGE)
    }

    fn draw(self: &Rc<Self>, w: &mut World, page: NodeIdx) {
        if self.pending.get().is_some() {
            return;
        }
        let target = self.target();
        let ctx = self.context.borrow().clone();
        self.button(w, page, "Choose Record", |s, w| {
            s.choosing_record.set(!s.choosing_record.get());
            w.notify(s.redraw.id);
        });
        if let Some(ctx) = &ctx {
            if let Some(r) = ctx.records.iter().find(|r| r.uid == target.record_uid) {
                look::label(w, page, TEXT, look::INK, &format!("Record: {}", r.label));
            }
            if self.choosing_record.get() {
                let range = self.choice_range(w, page, &self.record_page, ctx.records.len());
                for record in &ctx.records[range] {
                    let uid = record.uid.clone();
                    self.button(w, page, &record.label, move |s, w| {
                        s.choosing_record.set(false);
                        s.load(
                            w,
                            Target {
                                record_uid: uid.clone(),
                                data: s.target().data,
                            },
                        );
                    });
                }
            }
        }
        let row = crate::parts::row(w, page);
        for (data, label) in Data::ALL {
            let label = if target.data == data {
                format!("✓ {label}")
            } else {
                label.into()
            };
            self.button(w, row, &label, move |s, w| {
                s.load(w, Target { data, ..s.target() })
            });
        }
        look::paragraph(
            w,
            page,
            TEXT,
            look::INK,
            match target.data {
                Data::Record => {
                    "These rules bound Record access and future sharing. Existing roles, grants, and sync settings still apply."
                }
                Data::Place => {
                    "Choose an exact point or an approximate area for each inclusion. Approximate access withholds exact Record replication and address text. Linked places also require their own permission."
                }
                Data::LiveLocation => {
                    "Live coordinates expire. Choose an exact point or an approximate area for each inclusion. Person and Organ exclusions override named invitations. The controller retains exact access."
                }
            },
        );
        for (side, name) in ["Include", "Exclude"].into_iter().enumerate() {
            look::label(w, page, TEXT, look::INK, &format!("{name} conditions"));
            if self.rules[side].borrow().is_empty() {
                look::label(
                    w,
                    page,
                    TEXT,
                    look::INK,
                    if side == 0 {
                        "No additional Organ access"
                    } else {
                        "No excluded Organs"
                    },
                );
            }
            for (index, rule) in self.rules[side].borrow().iter().enumerate() {
                self.rule(w, page, side, index, rule, ctx.as_deref());
            }
            self.button(
                w,
                page,
                if side == 0 {
                    "Add inclusion"
                } else {
                    "Add exclusion"
                },
                move |s, w| {
                    if s.rules
                        .iter()
                        .map(|side| side.borrow().len())
                        .sum::<usize>()
                        >= 64
                    {
                        w.set(s.status, "At most 64 conditions are allowed".into());
                        return;
                    }
                    s.rules[side]
                        .borrow_mut()
                        .push(Draft::from_condition(&Condition::default()));
                    s.preview(w);
                    w.notify(s.redraw.id);
                },
            );
        }
        let row = crate::parts::row(w, page);
        self.button(w, row, "Preview rules", |s, w| s.preview(w));
        self.button(w, row, "Save visibility", |s, w| s.save(w));
        self.button(w, row, "Reload saved rules", |s, w| s.load(w, s.target()));
        look::paragraph(
            w,
            page,
            TEXT,
            look::INK,
            "Preview of these rules · existing roles and authentication also apply",
        );
        let lines = self.preview_lines;
        look::value_label(
            w,
            page,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            TEXT,
            look::INK,
            "Visibility preview",
            move |w| w.get(lines),
        );
        let status = self.status;
        let n = look::value_label(
            w,
            page,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            TEXT,
            look::INK,
            "Visibility status",
            move |w| w.get(status),
        );
        w.semantics(
            n,
            lince_content::rows::Semantics {
                role: lince_content::rows::Role::Label,
                name: Some("Visibility status".into()),
                live: Some(lince_content::rows::Live::Polite),
                ..Default::default()
            },
        );
        self.button(w, page, "Credits and licenses", |s, w| {
            s.credits.set(!s.credits.get());
            w.notify(s.redraw.id);
        });
        if self.credits.get() {
            look::label(
                w,
                page,
                TEXT,
                look::INK,
                "Accessibility · AccessKit contributors · MIT",
            );
            look::paragraph(
                w,
                page,
                TEXT,
                look::INK,
                lince_content::access::ACCESSKIT_NOTICE,
            );
        }
    }

    fn rule(
        self: &Rc<Self>,
        w: &mut World,
        page: NodeIdx,
        side: usize,
        index: usize,
        rule: &Rc<Draft>,
        ctx: Option<&Context>,
    ) {
        look::label(
            w,
            page,
            TEXT,
            look::INK,
            &format!("Condition {} · all selected criteria must match", index + 1),
        );
        let scope = if !rule.organs.borrow().is_empty() {
            "Selected Organs only"
        } else if rule.persons.borrow().is_empty() {
            "Any known authenticated Organ"
        } else {
            "Selected Persons on their authenticated devices"
        };
        look::label(w, page, TEXT, look::INK, scope);
        self.button(
            w,
            page,
            "Choose Organs and Persons for this condition",
            move |s, w| {
                let key = Some((side, index));
                s.principal_page.set(0);
                s.choosing_principals
                    .set(if s.choosing_principals.get() == key {
                        None
                    } else {
                        key
                    });
                w.notify(s.redraw.id);
            },
        );
        if let Some(ctx) = ctx {
            let choosing = self.choosing_principals.get() == Some((side, index));
            let total = ctx.organs.len() + ctx.persons.len();
            let range = if choosing {
                self.choice_range(w, page, &self.principal_page, total)
            } else {
                0..total
            };
            for (person, uid, label) in ctx
                .organs
                .iter()
                .map(|o| (false, &o.uid, &o.label))
                .chain(ctx.persons.iter().map(|p| (true, &p.uid, &p.label)))
                .skip(range.start)
                .take(range.len())
            {
                let values = if person { &rule.persons } else { &rule.organs };
                let selected = values.borrow().contains(uid);
                let label = if person {
                    format!("Person: {label}")
                } else {
                    label.clone()
                };
                if choosing {
                    let uid = uid.clone();
                    let r = rule.clone();
                    self.button(
                        w,
                        page,
                        &format!("{}{label}", if selected { "✓ " } else { "" }),
                        move |s, w| {
                            let values = if person { &r.persons } else { &r.organs };
                            let mut chosen = values.borrow_mut();
                            if let Some(i) = chosen.iter().position(|id| id == &uid) {
                                chosen.remove(i);
                            } else if chosen.len() < 64 {
                                chosen.push(uid.clone());
                            }
                            drop(chosen);
                            s.preview(w);
                            w.notify(s.redraw.id);
                        },
                    );
                } else if selected {
                    look::label(w, page, TEXT, look::INK, &label);
                }
            }
        }
        for lower in [true, false] {
            let (number, inclusive, name, yes, no) = if lower {
                (
                    &rule.lower,
                    &rule.lower_inclusive,
                    "Lower proximity bound (empty = no lower limit)",
                    "Lower: at least (≥)",
                    "Lower: greater than (>)",
                )
            } else {
                (
                    &rule.upper,
                    &rule.upper_inclusive,
                    "Upper proximity bound (empty = no upper limit)",
                    "Upper: at most (≤)",
                    "Upper: less than (<)",
                )
            };
            number.show(w, page, name);
            let r = rule.clone();
            self.button(
                w,
                page,
                if inclusive.get() { yes } else { no },
                move |s, w| {
                    let inclusive = if lower {
                        &r.lower_inclusive
                    } else {
                        &r.upper_inclusive
                    };
                    inclusive.set(!inclusive.get());
                    s.preview(w);
                    w.notify(s.redraw.id);
                },
            );
        }
        if side == 0 && self.target.borrow().data != Data::Record {
            rule.radius.show(
                w,
                page,
                "Area radius in metres (empty = exact point; 100–100000)",
            );
        }
        let removed = rule.clone();
        self.button(w, page, "Remove condition", move |s, w| {
            s.rules[side]
                .borrow_mut()
                .retain(|r| !Rc::ptr_eq(r, &removed));
            s.choosing_principals.set(None);
            s.preview(w);
            w.notify(s.redraw.id);
        });
    }
}

/// Contextual entry points from the Record, location and transfer components.
pub fn record_controls(w: &mut World, parent: NodeIdx, uid: String, open: fn(&mut World, Target)) {
    let row = crate::parts::row(w, parent);
    for (data, label) in [
        (Data::Record, "Record visibility"),
        (Data::Place, "Saved place visibility"),
        (Data::LiveLocation, "Live location visibility"),
    ] {
        let record_uid = uid.clone();
        look::button(w, row, label, move |w| {
            open(
                w,
                Target {
                    data,
                    record_uid: record_uid.clone(),
                },
            )
        });
    }
}

/// The panel's text size.
const TEXT: f32 = 15.0;

/// A button of the panel: the accent border, 6 padding, at least 36 high, its 15 px label.
fn button(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    crate::parts::styled_button(w, parent, label, false, TEXT, [6.0, 6.0], 36.0, f)
}
