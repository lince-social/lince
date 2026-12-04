//! The Kanban board (`05e` §12).
//!
//! The board is a source Area that spawns the task cards, with seven column Areas inside it, owned
//! by the Stage. Each column's entry rule sets its quantity and asserts its concept, its leaving
//! rule sets quantity 0 and retracts the concept; Dynamics applies them when a card is dropped,
//! and Content writes the result as one ordinary Record edit whose receipt goes back to Dynamics.
//! Column counts are values derived from the query's membership: they change when a row moves
//! between columns and at no other time. The query, the columns and their rules live as long as
//! the board (C-50); its settings (which Protein feeds it) are kept per item and saved.

use crate::card::{self, MUTED};
use crate::protein::{ProteinDef, protein_area_parts};
use lince_content::bus::{SubId, Value};
use lince_content::content::AreaStatus;
use lince_content::place::{AreaDef, SpawnMode};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Action, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::{AreaRules, Conflict, Decimal, ItemId, PauseReason, QuantityOp, Rule};
use lince_content::world::{Builder, FieldBinding, World};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The seven columns: title, quantity, concept (`05e` §12).
pub const COLUMNS: [(&str, i64, &str); 7] = [
    ("Backlog", 0, "backlog"),
    ("Todo", -1, "todo"),
    ("Next", -2, "next"),
    ("WIP", -3, "wip"),
    ("Review", -4, "review"),
    ("Done", 1, "done"),
    ("Documented", 2, "documented"),
];

/// The longest Protein reference the settings take, in bytes (as the Todo's, `05ah` #9).
pub const MAX_QUERY_BYTES: usize = 1024;

/// The Kanban's settings, saved with the workspace.
#[derive(Clone, Debug, PartialEq)]
pub struct KanbanDef {
    pub sub: SubId,
    /// The Protein that feeds the board.
    pub query: Arc<str>,
}

/// The entry and leaving rules of a column.
pub fn column_rules(quantity: i64, concept: &str) -> AreaRules {
    AreaRules {
        entry: Some(Rule {
            quantity: Some(QuantityOp::Set(Decimal::int(quantity))),
            assert: vec![concept.into()],
            ..Default::default()
        }),
        leaving: Some(Rule {
            quantity: Some(QuantityOp::Set(Decimal::int(0))),
            retract: vec![concept.into()],
            ..Default::default()
        }),
        enabled: true,
        filter: None,
    }
}

/// What a board keeps apart from its rows.
struct Kept {
    sub: SubId,
    /// The Protein the board shows.
    query: Signal<Arc<str>>,
    /// Whether its settings are open, and their unapplied text.
    settings: Signal<bool>,
    draft: RefCell<Arc<str>>,
}

/// The boards' kept state, by item.
#[derive(Default)]
pub struct KanbanStore {
    kept: PerItem<Kept>,
}

impl KanbanStore {
    /// The settings to save with the workspace.
    pub fn settings(&self, w: &World, item: ItemId) -> Option<KanbanDef> {
        let k = self.kept.get(w, item)?;
        Some(KanbanDef {
            sub: k.sub,
            query: w.peek(k.query).unwrap_or_default(),
        })
    }

    /// The board was closed: its kept state goes with it.
    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.kept.forget(w, item);
    }
}

/// The builder of a Kanban item, with its own kept state.
pub fn kanban(def: KanbanDef) -> Builder {
    kanban_in(def, Rc::new(KanbanStore::default()))
}

/// The builder of a Kanban item whose kept state lives in `store`.
pub fn kanban_in(def: KanbanDef, store: Rc<KanbanStore>) -> Builder {
    kanban_parts(def, store).0
}

/// The columns' Areas and their rules, which go to Dynamics once the Stage has named the Areas
/// and again only when they change (C-47): 680 × 640 each, side by side (`05e` §12).
fn columns(w: &mut World, item: ItemId, blueprint: Option<&[AreaDef]>) -> Signal<bool> {
    let defs: Vec<AreaDef> = (0..COLUMNS.len())
        .map(|k| AreaDef {
            key: k as u32 + 1,
            rect: [8.0 + k as f32 * 688.0, 48.0, 680.0, 640.0],
            sort: None,
            attract: true,
            ..Default::default()
        })
        .collect();
    w.areas(
        item,
        blueprint
            .filter(|areas| !areas.is_empty())
            .map_or(defs, |areas| areas.to_vec()),
    );
    let enabled = w.signal(blueprint.is_none());
    w.effect(move |w| {
        let _ = w.placed_signal();
        let active = w.get(enabled);
        w.untrack(|w| {
            for (k, &(_, qty, concept)) in COLUMNS.iter().enumerate() {
                let mut rules = column_rules(qty, concept);
                rules.enabled = active;
                w.set_area_rules(item, k as u32 + 1, Some(rules));
            }
        });
    });
    w.on_shell(Rc::new(
        move |w: &mut World, ev: &lince_content::world::ShellEvent| {
            if let lince_content::world::ShellEvent::AreaCrossing { item: card, change } = ev
                && !change.held
                && !change.entered.is_empty()
                && !change.left.is_empty()
                && w.items.get(card).is_some_and(|c| c.owner == Some(item))
            {
                w.report_operation(item, "move a task");
            }
        },
    ));
    enabled
}

/// The builder of a Kanban item and its binder: the binder makes the board's data binding (its
/// cards' query and placements, the columns and their rules) once, when the board is declared
/// (`World::add_bound_item`); the builder makes its rows, and the binding too if the binder never
/// ran.
pub fn kanban_parts(
    def: KanbanDef,
    store: Rc<KanbanStore>,
) -> (Builder, lince_content::world::Binder) {
    blueprint_parts(def, store, None)
}

/// An authored board uses the checked region geometry supplied by its placement factory.
pub fn blueprint_parts(
    def: KanbanDef,
    store: Rc<KanbanStore>,
    blueprint: Option<Arc<[AreaDef]>>,
) -> (Builder, lince_content::world::Binder) {
    let mut p = ProteinDef::new("Tasks", &def.query, def.sub);
    p.spawn = SpawnMode::InAreas { areas: Vec::new() };
    p.columns = 1;
    let (cards, cards_bind) = protein_area_parts(p);
    let made: Rc<PerItem<Signal<bool>>> = Rc::default();
    let (m2, cb) = (made.clone(), cards_bind.clone());
    let region_binding = blueprint.clone();
    let binder: lince_content::world::Binder = Rc::new(move |w: &mut World, item| {
        cb(w, item);
        m2.get_or_make(w, item, |w| columns(w, item, region_binding.as_deref()));
    });
    let builder: Builder = Rc::new(move |w: &mut World, item, root| {
        let k = store.kept.get_or_make(w, item, |w| Kept {
            sub: def.sub,
            query: w.signal(def.query.clone()),
            settings: w.signal(false),
            draft: RefCell::new(def.query.clone()),
        });
        let sub = k.sub;
        let q = w.schema.id("quantity");
        let outer = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(6.0)
                .pad(8.0),
            crate::look::panel_visual(),
        );
        let bar = w.node(
            outer,
            NodeKind::Box,
            LayoutStyle::row().w(Sizing::Fill(1.0)).gap(12.0),
            Visual::NONE,
        );
        let title = w.label(
            bar,
            LayoutStyle::default(),
            card::text(15.0, card::INK),
            "Kanban",
        );
        w.semantics(
            title,
            Semantics {
                role: Role::Label,
                ..Default::default()
            },
        );
        let k1 = k.clone();
        let sb = w.label(
            bar,
            LayoutStyle::default().pad(2.0),
            card::text(12.0, card::ACCENT),
            crate::look::tr(crate::look::Tr::Settings),
        );
        w.on_click(
            sb,
            Action::Fn(Rc::new(move |w: &mut World, _| {
                let open = w.peek(k1.settings).unwrap_or(false);
                w.set(k1.settings, !open);
            })),
        );
        w.semantics(
            sb,
            Semantics {
                role: Role::Button,
                name: Some("Settings".into()),
                ..Default::default()
            },
        );
        let panel = w.node(
            outer,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
            Visual::NONE,
        );
        let k2 = k.clone();
        let enable = *made.get_or_make(w, item, |w| columns(w, item, blueprint.as_deref()));
        let authored = blueprint.is_some();
        w.effect(move |w| {
            if !w.get(k2.settings) {
                return;
            }
            settings_panel(w, panel, &k2);
            if authored {
                let active = w.get(enable);
                let label = if active {
                    "Disable column rules"
                } else {
                    "Enable column rules"
                };
                let toggle = w.label(
                    panel,
                    LayoutStyle::default().pad(4.0),
                    card::text(12.0, card::ACCENT),
                    label,
                );
                w.semantics(
                    toggle,
                    Semantics {
                        role: Role::Button,
                        name: Some(label.into()),
                        ..Default::default()
                    },
                );
                w.on_click(
                    toggle,
                    Action::Fn(Rc::new(move |w, _| w.set(enable, !active))),
                );
            }
        });
        let board = w.node(
            outer,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(8.0),
            Visual::NONE,
        );
        let src = w.node(
            board,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fixed(0.0))
                .h(Sizing::Fixed(0.0))
                .clip(),
            Visual::NONE,
        );
        cards(w, item, src);
        for (k, &(title, qty, concept)) in COLUMNS.iter().enumerate() {
            let col = w.node(
                board,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fit)
                    .gap(4.0)
                    .pad(6.0),
                Visual {
                    fill: crate::look::FIELD,
                    ..Visual::NONE
                },
            );
            let head = w.node(
                col,
                NodeKind::Box,
                LayoutStyle::row().w(Sizing::Fill(1.0)).gap(6.0),
                Visual::NONE,
            );
            w.label(
                head,
                LayoutStyle::default(),
                card::text(14.0, card::INK),
                title,
            );
            let count = w.memo(move |w| {
                let keys = w.sub_keys(sub);
                let recs = w
                    .store
                    .subs
                    .get(&sub)
                    .map(|s| s.records.clone())
                    .unwrap_or_default();
                keys.iter()
                    .filter(|k| {
                        q.is_some_and(|q| {
                            w.cell(recs.get(k).copied().unwrap_or(**k), q) == Value::Int(qty)
                        })
                    })
                    .count()
            });
            let c = w.bound_label(
                head,
                LayoutStyle::default(),
                card::text(12.0, MUTED),
                move |w| w.read(count).to_string().into(),
            );
            w.semantics(
                c,
                Semantics {
                    role: Role::Label,
                    name: Some(format!("{title} count").into()),
                    ..Default::default()
                },
            );
            let add = w.label(
                head,
                LayoutStyle::default().pad(2.0),
                card::text(12.0, card::ACCENT),
                "+",
            );
            let concept_s: Arc<str> = concept.into();
            w.on_click(
                add,
                Action::Fn(Rc::new(move |w: &mut World, _| {
                    let mut values = Vec::new();
                    if let Some(q) = q {
                        values.push((q, Value::Int(qty)));
                    }
                    if let Some(c) = w.schema.id("concept") {
                        values.push((c, Value::Text(concept_s.clone())));
                    }
                    w.create_record(values);
                })),
            );
            w.semantics(
                add,
                Semantics {
                    role: Role::Button,
                    name: Some(format!("Add a task to {title}").into()),
                    ..Default::default()
                },
            );
            column_status(w, col, item, k as u32 + 1, title);
        }
    });
    (builder, binder)
}

/// A column whose rules Dynamics suspended or paused says so, with "Resume" (`05z` §6, R22).
fn column_status(
    w: &mut World,
    col: lince_content::rows::NodeIdx,
    item: ItemId,
    key: u32,
    title: &'static str,
) {
    let holder = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    w.effect(move |w| {
        let _ = w.placed_signal();
        let Some(area) = w.area_id(item, key) else {
            return;
        };
        let why = match w.area_status(area) {
            AreaStatus::Active => return,
            AreaStatus::Suspended(Conflict::Refused) => {
                "Property changes inactive. The backend refused a change this column asked for."
            }
            AreaStatus::Suspended(_) => {
                "Property changes inactive. Overlapping Areas request conflicting Record changes."
            }
            AreaStatus::Paused(PauseReason::Cycle) => {
                "Paused: cards crossed this column back and forth too often."
            }
            AreaStatus::Paused(_) => "Paused: too many Records are remembered.",
        };
        let l = w.label(
            holder,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            card::text(11.0, MUTED),
            why,
        );
        w.semantics(
            l,
            Semantics {
                role: Role::Label,
                name: Some(format!("{title} rules").into()),
                live: Some(lince_content::rows::Live::Polite),
                ..Default::default()
            },
        );
        let b = w.label(
            holder,
            LayoutStyle::default().pad(2.0),
            card::text(12.0, card::ACCENT),
            crate::look::tr(crate::look::Tr::Resume),
        );
        w.on_click(
            b,
            Action::Fn(Rc::new(move |w: &mut World, _| w.resume_area(area))),
        );
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some(format!("Resume {title}").into()),
                ..Default::default()
            },
        );
    });
}

/// The settings panel: the Protein reference, "Apply" (the board's query is issued again with
/// it) and "Cancel".
fn settings_panel(w: &mut World, panel: lince_content::rows::NodeIdx, k: &Rc<Kept>) {
    let row = w.node(
        panel,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    let f = w.field(
        row,
        LayoutStyle::default().w(Sizing::Fixed(420.0)).pad(4.0),
        crate::look::field_visual(),
        card::text(13.0, card::INK),
        FieldBinding::Local,
        false,
    );
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some("Protein name, slug or uid".into()),
            ..Default::default()
        },
    );
    let draft = k.draft.borrow().clone();
    w.set_field_text(f, &draft);
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = 4096;
    }
    let kd = k.clone();
    w.on_cleanup(move |w| {
        if let Some(t) = w.field_text(f) {
            *kd.draft.borrow_mut() = Arc::from(t);
        }
    });
    let msg = w.signal(Arc::<str>::from(""));
    let ka = k.clone();
    let apply = w.label(
        row,
        LayoutStyle::default().pad(4.0),
        card::text(13.0, card::ACCENT),
        crate::look::tr(crate::look::Tr::Apply),
    );
    w.on_click(
        apply,
        Action::Fn(Rc::new(move |w: &mut World, _| {
            let name = w
                .field_text(f)
                .map(|t| t.trim().to_string())
                .unwrap_or_default();
            if name.is_empty() {
                return w.set(msg, Arc::from("Name a Protein to show"));
            }
            if name.len() > MAX_QUERY_BYTES {
                return w.set(msg, Arc::from("Protein reference is too long"));
            }
            let query: Arc<str> = name.into();
            w.set(ka.query, query.clone());
            let demand = w.store.subs.get(&ka.sub).map(|s| s.demand.clone());
            if let Some(d) = demand {
                w.subscribe(ka.sub, query, d);
            }
            w.set(ka.settings, false);
        })),
    );
    w.semantics(
        apply,
        Semantics {
            role: Role::Button,
            name: Some("Apply".into()),
            ..Default::default()
        },
    );
    let kc = k.clone();
    let cancel = w.label(
        row,
        LayoutStyle::default().pad(4.0),
        card::text(13.0, MUTED),
        crate::look::tr(crate::look::Tr::Cancel),
    );
    w.on_click(
        cancel,
        Action::Fn(Rc::new(move |w: &mut World, _| w.set(kc.settings, false))),
    );
    w.semantics(
        cancel,
        Semantics {
            role: Role::Button,
            name: Some("Cancel".into()),
            ..Default::default()
        },
    );
    let m = w.bound_label(
        panel,
        LayoutStyle::default(),
        card::text(12.0, MUTED),
        move |w| w.get(msg),
    );
    w.semantics(
        m,
        Semantics {
            role: Role::Label,
            name: Some("settings status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
}
