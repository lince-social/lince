//! What Life's panels share: a form's texts kept apart from its rows, choices that cycle, questions
//! asked of the Cell (`runs::Ask`) and live lists' rows (`queries::LifeQuery::Rows`).
//!
//! A panel is built only while it is open, so what the user typed lives here, in the component's kept
//! state: a field writes its text into [`Texts`] as it changes, and a field built again starts
//! from it. Nothing here runs at rest.

use crate::queries::LifeQuery;
use crate::runs::{Answer, Ask, LifeRun};
use lince_content::bus::{FieldId, MutationId, RecordId, SubDemand, SubId, Value};
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{FieldBinding, World};
use lince_controls::look::{self, INK, MUTED};
use serde_json::Value as J;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// A form's texts, as typed: kept while its rows are not built.
pub struct Texts {
    cells: RefCell<Vec<Arc<str>>>,
    /// The field that shows each text, while one is built.
    nodes: RefCell<Vec<NodeIdx>>,
    /// Counts the changes, for what follows the form.
    rev: Signal<u32>,
}

impl Texts {
    pub fn new(w: &mut World, initial: &[&str]) -> Rc<Texts> {
        Texts::from(w, initial.iter().map(|t| Arc::from(*t)).collect())
    }

    pub fn from(w: &mut World, cells: Vec<Arc<str>>) -> Rc<Texts> {
        let nodes = vec![NIL; cells.len()];
        Rc::new(Texts {
            cells: RefCell::new(cells),
            nodes: RefCell::new(nodes),
            rev: w.signal(0),
        })
    }

    /// Text `i` as typed.
    pub fn get(&self, i: usize) -> Arc<str> {
        self.cells.borrow().get(i).cloned().unwrap_or_default()
    }

    /// Text `i` without the spaces around it.
    pub fn trimmed(&self, i: usize) -> String {
        self.get(i).trim().to_string()
    }

    pub fn all(&self) -> Vec<Arc<str>> {
        self.cells.borrow().clone()
    }

    /// Makes the computation that calls it follow every change of the form.
    pub fn track(&self, w: &mut World) {
        let _ = w.get(self.rev);
    }

    /// Whether the signals behind the form still exist (its component was not closed).
    pub fn alive(&self, w: &World) -> bool {
        w.rt_ref().signal_alive(self.rev.id)
    }

    fn changed(&self, w: &mut World) {
        let rev = w.untrack(|w| w.peek(self.rev)).unwrap_or(0);
        w.untrack(|w| w.set(self.rev, rev.wrapping_add(1)));
    }

    /// Sets text `i`: its field shows it at once when it is built.
    pub fn set(&self, w: &mut World, i: usize, text: &str) {
        if &*self.get(i) == text {
            return;
        }
        if let Some(c) = self.cells.borrow_mut().get_mut(i) {
            *c = Arc::from(text);
        }
        let node = self.nodes.borrow().get(i).copied().unwrap_or(NIL);
        if node != NIL && w.rows.is_live(node) {
            w.set_field_text(node, text);
        }
        self.changed(w);
    }

    /// Replaces every text.
    pub fn set_all(&self, w: &mut World, texts: &[&str]) {
        for (i, t) in texts.iter().enumerate() {
            self.set(w, i, t);
        }
    }

    /// Makes field `f` the one that shows and edits text `i`.
    pub fn bind(self: &Rc<Self>, w: &mut World, f: NodeIdx, i: usize) {
        if let Some(n) = self.nodes.borrow_mut().get_mut(i) {
            *n = f;
        }
        let t = self.clone();
        w.effect(move |w| {
            let Some((now, _)) = w.field_value(f) else {
                return;
            };
            if t.get(i) != now {
                if let Some(c) = t.cells.borrow_mut().get_mut(i) {
                    *c = now;
                }
                t.changed(w);
            }
        });
        let t = self.clone();
        w.on_cleanup(move |_w| {
            if let Some(n) = t.nodes.borrow_mut().get_mut(i)
                && *n == f
            {
                *n = NIL;
            }
        });
    }

    /// A one-line field of text `i`, named `name`.
    pub fn line(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        l: LayoutStyle,
        i: usize,
        name: &str,
        max_chars: usize,
    ) -> NodeIdx {
        let f = look::input(w, parent, l, name, &self.get(i), max_chars);
        self.bind(w, f, i);
        f
    }

    /// A caption above a one-line field of text `i`; the caption is the field's name.
    pub fn input(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        i: usize,
        caption: &str,
        max_chars: usize,
    ) -> NodeIdx {
        w.label(
            parent,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(look::SMALL, MUTED),
            caption,
        );
        let f = self.line(
            w,
            parent,
            LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
            i,
            caption,
            max_chars,
        );
        look::tip(w, f, caption, false);
        f
    }

    /// A caption above a field of several lines of text `i`, at most `tall` px before it scrolls.
    pub fn area(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        i: usize,
        caption: &str,
        max_chars: usize,
        tall: f32,
    ) -> NodeIdx {
        w.label(
            parent,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(look::SMALL, MUTED),
            caption,
        );
        let l = LayoutStyle {
            min: [0.0, 58.0],
            max: [f32::INFINITY, tall],
            ..LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0).clip()
        };
        let f = w.field(
            parent,
            l,
            look::field_visual(),
            look::text(look::BODY, INK),
            FieldBinding::Local,
            true,
        );
        w.semantics(
            f,
            Semantics {
                role: Role::TextInput,
                name: Some(caption.into()),
                ..Default::default()
            },
        );
        if let Some(fs) = w.fields.get_mut(&f) {
            fs.field.max_chars = max_chars;
        }
        let text = self.get(i);
        if !text.is_empty() {
            w.set_field_text(f, &text);
        }
        self.bind(w, f, i);
        f
    }
}

/// A button that reads one of `captions` and moves to the next when pressed (a toggle of two, or
/// a choice of more); `then` runs after each press. Its name is its caption.
pub fn cycle(
    w: &mut World,
    parent: NodeIdx,
    choice: Signal<usize>,
    captions: &'static [&'static str],
    then: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = captions.len().max(1);
    let b = look::toggle(
        w,
        parent,
        move |w| {
            captions
                .get(w.get(choice) % n)
                .copied()
                .unwrap_or("")
                .into()
        },
        move |w| {
            let at = w.peek(choice).unwrap_or(0);
            w.set(choice, (at + 1) % n);
            then(w);
        },
    );
    if n == 2 {
        w.effect(move |w| {
            let on = w.get(choice) % 2 == 1;
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    checked: Some(on),
                    ..Default::default()
                },
            );
        });
    }
    b
}

/// A button that is on or off: `label` names it, and it says its state (X3).
pub fn switch(
    w: &mut World,
    parent: NodeIdx,
    on: Signal<bool>,
    label: impl Fn(bool) -> Arc<str> + 'static,
    then: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = look::toggle(
        w,
        parent,
        move |w| label(w.get(on)),
        move |w| {
            let now = w.peek(on).unwrap_or(false);
            w.set(on, !now);
            then(w);
        },
    );
    w.effect(move |w| {
        let now = w.get(on);
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                checked: Some(now),
                ..Default::default()
            },
        );
    });
    b
}

/// A named group of a panel's rows: a column under a heading, announced as one section (X3).
pub fn section(w: &mut World, parent: NodeIdx, title: &str) -> NodeIdx {
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    w.semantics(
        col,
        Semantics {
            role: Role::Group,
            name: Some(title.into()),
            ..Default::default()
        },
    );
    self::title(w, col, title);
    col
}

/// An old castle's editor box: its minimum height held the inside, and the editor's line ("Control
/// border thickness") came on top, at both edges (a 36 high editor took 38, as the old pictures
/// show). `l` is the field's layout; its minimum height (and with `fixed` its maximum: an editor
/// of so many visible lines) follows the theme's border.
pub fn editor_height(w: &mut World, field: NodeIdx, l: LayoutStyle, inside: f32, fixed: bool) {
    w.effect(move |w| {
        let edge = lince_controls::theme::number(w, lince_controls::theme::Token::ControlBorder);
        let h = inside + 2.0 * edge;
        w.untrack(|w| {
            w.set_layout(
                field,
                LayoutStyle {
                    min: [l.min[0], h],
                    max: [l.max[0], if fixed { h } else { l.max[1] }],
                    ..l
                },
            )
        });
    });
}

/// A title inside a panel (the old castles' 16 px Ink label).
pub fn title(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    look::label(w, parent, look::LEAD, INK, s)
}

/// A wrapped line of plain text.
pub fn text(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    look::paragraph(w, parent, look::SMALL, INK, s)
}

/// A wrapped note in the quiet colour.
pub fn note(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    look::paragraph(w, parent, look::SMALL, MUTED, s)
}

/// A part of a panel that exists only while `shown` says so: `build` makes its rows, which go when
/// `shown` changes (and are made again from the kept state when it comes back).
pub fn part<T: PartialEq + Clone + 'static>(
    w: &mut World,
    parent: NodeIdx,
    gap: f32,
    mut shown: impl FnMut(&mut World) -> Option<T> + 'static,
    build: impl Fn(&mut World, NodeIdx, T) + 'static,
) -> NodeIdx {
    let slot = look::column(w, parent, gap);
    let what = w.memo(move |w| shown(w));
    w.effect(move |w| {
        let Some(v) = w.read(what) else { return };
        w.untrack(|w| build(w, slot, v));
    });
    slot
}

/// The latest question of one kind: asking again forgets the one before, so an older answer that
/// comes later is dropped (`05ag` §E).
#[derive(Clone, Copy)]
pub struct Latest {
    run: Signal<Option<MutationId>>,
}

/// Where a question stands.
#[derive(Debug, PartialEq)]
pub enum Asked<'a> {
    /// Nothing was asked (or it was forgotten).
    No,
    /// Asked, no answer yet.
    Waiting,
    Answer(&'a J),
    /// The Cell's refusal, as sent.
    Failed(&'a str),
    Stopped,
}

impl Latest {
    pub fn new(w: &mut World) -> Latest {
        Latest {
            run: w.signal(None),
        }
    }

    /// Asks `a` for `owner`, about `record`; the question asked before is forgotten.
    pub fn ask(
        &self,
        w: &mut World,
        owner: ItemId,
        record: Option<RecordId>,
        a: Ask,
    ) -> MutationId {
        self.clear(w);
        let id = w.run(Some(owner), record, &LifeRun::Ask(a).spec());
        w.set(self.run, Some(id));
        id
    }

    /// Forgets the question: it is stopped if it is under way, and its answer goes.
    pub fn clear(&self, w: &mut World) {
        if let Some(old) = w.peek(self.run).flatten() {
            w.forget_run(old);
            w.set(self.run, None);
        }
    }

    /// The question's run, untracked.
    pub fn id(&self, w: &World) -> Option<MutationId> {
        w.peek(self.run).flatten()
    }

    /// Whether the signals behind it still exist.
    pub fn alive(&self, w: &World) -> bool {
        w.rt_ref().signal_alive(self.run.id)
    }

    /// Whether an answer is still to come, tracked.
    pub fn waiting(&self, w: &mut World) -> bool {
        self.read(w, |a| a == Asked::Waiting)
    }

    /// Where the question stands, tracked: the computation that calls it runs again when the
    /// answer arrives or changes.
    pub fn read<R>(&self, w: &mut World, f: impl FnOnce(Asked<'_>) -> R) -> R {
        let state = w.get(self.run).and_then(|id| w.run_state(id));
        with_asked(state.as_ref(), f)
    }
}

/// A run's state as a question's.
pub fn with_asked<R>(state: Option<&RunState>, f: impl FnOnce(Asked<'_>) -> R) -> R {
    fn answer(r: Option<&lince_content::bus::Reply>) -> Option<&J> {
        r.and_then(|r| r.get::<Answer>()).map(|a| &a.0)
    }
    match state {
        None => f(Asked::No),
        Some(RunState::Failed(why)) => f(Asked::Failed(why)),
        Some(RunState::Running(p) | RunState::Stopping(p)) => match answer(p.partial.as_ref()) {
            Some(v) => f(Asked::Answer(v)),
            None => f(Asked::Waiting),
        },
        Some(RunState::Done(r)) => match answer(r.as_ref()) {
            Some(v) => f(Asked::Answer(v)),
            None => f(Asked::Answer(&J::Null)),
        },
        Some(RunState::Stopped(r)) => match answer(r.as_ref()) {
            Some(v) => f(Asked::Answer(v)),
            None => f(Asked::Stopped),
        },
    }
}

/// Asks `a` once and runs `then` with its answer or its refusal (the plain reason) when it ends;
/// nothing runs when the question is forgotten first.
pub fn ask_then(
    w: &mut World,
    owner: ItemId,
    record: Option<RecordId>,
    a: Ask,
    then: impl FnOnce(&mut World, Result<&J, &str>) + 'static,
) -> MutationId {
    let id = w.run(Some(owner), record, &LifeRun::Ask(a).spec());
    w.on_run_end(id, move |w, state| {
        with_asked(Some(state), |asked| match asked {
            Asked::Answer(v) => then(w, Ok(v)),
            Asked::Failed(why) => then(w, Err(plain(why))),
            _ => then(w, Err("Stopped")),
        });
    });
    id
}

/// A refusal's plain reason: without the backend's "conflict: ", "forbidden: ", "store: ",
/// "consequence: " or "invalid-input: " in front, nor "encountered unexpected or invalid data: ".
pub fn plain(reason: &str) -> &str {
    let mut r = reason;
    loop {
        match [
            "conflict: ",
            "forbidden: ",
            "store: ",
            "consequence: ",
            "invalid-input: ",
            "encountered unexpected or invalid data: ",
        ]
        .iter()
        .find_map(|p| r.strip_prefix(p))
        {
            Some(rest) => r = rest,
            None => return r,
        }
    }
}

/// The fields a live list's rows carry.
#[derive(Clone, Copy, Debug)]
pub struct RowFields {
    pub name: Option<FieldId>,
    pub slug: Option<FieldId>,
    pub head: Option<FieldId>,
    pub revision: Option<FieldId>,
    pub quantity: Option<FieldId>,
    pub data: Option<FieldId>,
}

impl RowFields {
    pub fn of(w: &World) -> RowFields {
        RowFields {
            name: w.schema.id("name"),
            slug: w.schema.id("slug"),
            head: w.schema.id("head"),
            revision: w.schema.id("revision"),
            quantity: w.schema.id("quantity"),
            data: w.schema.id("life_data"),
        }
    }

    fn ids(&self) -> Vec<FieldId> {
        [
            self.name,
            self.slug,
            self.head,
            self.revision,
            self.quantity,
            self.data,
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// One row of a live list.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: RecordId,
    /// The row's name: its `life_data`'s, else its `name` cell.
    pub name: Arc<str>,
    pub slug: Arc<str>,
    pub head: Arc<str>,
    pub revision: i64,
    /// The row's `life_data`, read.
    pub data: Rc<J>,
}

/// Opens the live list `what` (narrowed by `arg`) as `item`'s query `sub`: paused while the item
/// has no rows, ended when it is closed.
pub fn open_rows(w: &mut World, item: ItemId, sub: SubId, what: &str, arg: &str) {
    let fields = RowFields::of(w).ids();
    w.open_query(
        item,
        sub,
        LifeQuery::Rows {
            what: what.into(),
            arg: arg.into(),
        }
        .to_query(),
        SubDemand {
            live: true,
            window: 0..u32::MAX,
            fields: fields.into(),
            keys_only: false,
        },
    );
}

/// Lets a list opened with [`open_rows`] go (its panel closed).
pub fn close_rows(w: &mut World, sub: SubId) {
    if w.store.subs.remove(&sub).is_some() {
        w.store
            .out
            .push(lince_content::bus::Request::Unsubscribe { sub });
    }
}

fn cell_text(w: &mut World, r: RecordId, f: Option<FieldId>) -> Arc<str> {
    match f.map(|f| w.cell(r, f)) {
        Some(Value::None) | None => Arc::from(""),
        Some(v) => v.display(),
    }
}

/// One row of a live list, tracked: the computation that calls it follows that row's cells. Its
/// name and revision are those its `life_data` gives (`"name"`, `"revision"`), else its cells': a
/// list whose rows are Records other components show keeps what is the list's own out of the Record's
/// cells, so two queries never write one cell differently.
pub fn row(w: &mut World, f: &RowFields, id: RecordId) -> Row {
    let data: J = serde_json::from_str(&cell_text(w, id, f.data)).unwrap_or(J::Null);
    let revision = match data.get("revision").and_then(J::as_i64) {
        Some(r) => r,
        None => match f.revision.map(|f| w.cell(id, f)) {
            Some(Value::Int(i)) => i,
            Some(Value::Float(x)) => x as i64,
            _ => 0,
        },
    };
    let name = match data.get("name").and_then(J::as_str) {
        Some(n) => Arc::from(n),
        None => cell_text(w, id, f.name),
    };
    Row {
        id,
        name,
        slug: cell_text(w, id, f.slug),
        head: cell_text(w, id, f.head),
        revision,
        data: Rc::new(data),
    }
}

/// The Records of a live list, in its order, tracked on its membership only.
pub fn row_ids(w: &mut World, sub: SubId) -> Vec<RecordId> {
    let keys = w.sub_keys(sub);
    let recs = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    keys.into_iter()
        .map(|key| recs.get(&key).copied().unwrap_or(key))
        .collect()
}

/// Every row of a live list, tracked (a short list: its rows are read whole).
pub fn rows(w: &mut World, sub: SubId) -> Vec<Row> {
    let f = RowFields::of(w);
    row_ids(w, sub)
        .into_iter()
        .map(|id| row(w, &f, id))
        .collect()
}

/// Why a live list cannot be read, tracked on nothing: the Cell's reason when it closed the query.
pub fn rows_refusal(w: &World, sub: SubId) -> Option<Arc<str>> {
    w.store.subs.get(&sub).and_then(|s| s.closed.clone())
}

/// A text of a JSON object, or "".
pub fn jstr<'a>(v: &'a J, key: &str) -> &'a str {
    v.get(key).and_then(J::as_str).unwrap_or("")
}

/// A whole number of a JSON object.
pub fn jint(v: &J, key: &str) -> Option<i64> {
    v.get(key).and_then(J::as_i64)
}

/// A yes or no of a JSON object; absent: no.
pub fn jbool(v: &J, key: &str) -> bool {
    v.get(key).and_then(J::as_bool).unwrap_or(false)
}

/// The items of a JSON list in an object; absent: none.
pub fn jlist<'a>(v: &'a J, key: &str) -> &'a [J] {
    v.get(key)
        .and_then(J::as_array)
        .map_or(&[][..], Vec::as_slice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_lose_the_backends_prefixes() {
        assert_eq!(
            plain("conflict: Rule changed. Refresh before saving."),
            "Rule changed. Refresh before saving."
        );
        assert_eq!(
            plain(
                "store: encountered unexpected or invalid data: retired Karma Frequencies cannot be revised"
            ),
            "retired Karma Frequencies cannot be revised"
        );
        assert_eq!(
            plain(
                "conflict: encountered unexpected or invalid data: a rule still reads that frequency"
            ),
            "a rule still reads that frequency"
        );
        assert_eq!(plain("No Cell connection"), "No Cell connection");
    }

    #[test]
    fn a_questions_state_is_its_runs() {
        use lince_content::bus::{Progress, Reply};
        let answer = |v: J| Some(Reply::new(Answer(v)));
        with_asked(None, |a| assert_eq!(a, Asked::No));
        with_asked(Some(&RunState::Running(Progress::default())), |a| {
            assert_eq!(a, Asked::Waiting)
        });
        with_asked(
            Some(&RunState::Running(Progress {
                partial: answer(serde_json::json!(3)),
                ..Progress::default()
            })),
            |a| assert_eq!(a, Asked::Answer(&serde_json::json!(3))),
        );
        with_asked(
            Some(&RunState::Done(answer(serde_json::json!({"a": 1})))),
            |a| assert_eq!(a, Asked::Answer(&serde_json::json!({"a": 1}))),
        );
        with_asked(Some(&RunState::Done(None)), |a| {
            assert_eq!(a, Asked::Answer(&J::Null))
        });
        with_asked(Some(&RunState::Failed("forbidden: no".into())), |a| {
            assert_eq!(a, Asked::Failed("forbidden: no"))
        });
        with_asked(Some(&RunState::Stopped(None)), |a| {
            assert_eq!(a, Asked::Stopped)
        });
    }
}
