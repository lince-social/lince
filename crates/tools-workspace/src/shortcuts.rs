//! The shortcut editor (`05ac` §7, parity SK): the list of commands with their combinations,
//! searched and filtered, edited in a draft by capturing a combination, checked against the rules
//! of [`crate::keys`] and the draft's conflicts, and saved together.
//!
//! It is the edit panel's Shortcuts page. The command table and the active bindings come from the
//! Program (`Model::command_table`, `Model::bindings`); the draft is the editor's view state and
//! nothing applies until Save hands it to the Program, which writes `interface.lingua` and the Stage
//! reads it. While capturing, the editor asks the Stage for every key first
//! (`Request::CaptureKeys`, `05d` §6 step 1); the Stage's key reaches [`capture`] with its
//! modifiers.

use crate::keys::{self, Bindings, Chord, CommandDef, ModKey};
use lince_controls::look::{self, ACCENT, BODY, INK, MUTED, SMALL};
use lince_controls::screen::{self, Request};
use crate::model::{Model, Op};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use std::rc::Rc;
use std::sync::Arc;

/// The search field's limit (SK25).
pub const MAX_SEARCH: usize = 120;
/// A row of the list.
pub const ROW_H: f32 = 72.0;

pub const CAPTURE: &str = "Press the combination. Escape cancels capture.";
pub const REVIEW: &str = "Review the combination, then Validate (Enter) or Cancel (Escape).";
pub const ADDED: &str = "Combination added to draft. Review all affected commands before Save.";
pub const CANCELLED: &str = "Capture cancelled; the draft is unchanged.";
pub const UNBOUND_MSG: &str = "Binding removed in draft.";
pub const DEFAULT_MSG: &str = "Default restored in draft.";
pub const ALL_DEFAULTS: &str = "All command defaults restored in draft. Review changes before Save.";
pub const MOD_CHANGED: &str = "Mod changed in draft. Review any overlapping combinations.";
pub const RELOADED: &str = "Active bindings loaded. Unsaved binding changes were discarded.";
pub const FINISH_CAPTURE: &str = "Validate or cancel the captured combination first.";

/// What the editor keeps apart from its rows.
pub struct EditorState {
    /// The draft: a copy of the active bindings until Save (SK50).
    pub draft: Signal<Bindings>,
    /// The bindings the draft started from (a change underneath is shown, SK53).
    pub base: Signal<Bindings>,
    /// The command being captured and its candidate.
    pub capturing: Signal<Option<(Arc<str>, Option<Chord>)>>,
    pub message: Signal<Arc<str>>,
    /// Show only the affected commands (SK26).
    pub affected_only: Signal<bool>,
    /// Commands changed or in a conflict since the draft began.
    pub affected: Signal<Vec<Arc<str>>>,
    pub search: Signal<Arc<str>>,
    /// The item the editor is shown in, for the Stage's key capture.
    pub item: std::cell::Cell<ItemId>,
}

impl EditorState {
    pub fn new(w: &mut World) -> EditorState {
        EditorState {
            draft: w.signal(Bindings::default()),
            base: w.signal(Bindings::default()),
            capturing: w.signal(None),
            message: w.signal(Arc::from("")),
            affected_only: w.signal(false),
            affected: w.signal(Vec::new()),
            search: w.signal(Arc::from("")),
            item: std::cell::Cell::new(0),
        }
    }

    /// Starts a draft from the active bindings.
    pub fn begin(&self, w: &mut World, active: Bindings) {
        w.set(self.draft, active.clone());
        w.set(self.base, active);
        w.set(self.affected, Vec::new());
        w.set(self.capturing, None);
    }
}

fn say(w: &mut World, st: &EditorState, msg: &str) {
    w.set(st.message, Arc::from(msg));
}

fn mark_affected(w: &mut World, st: &EditorState, cmds: &[CommandDef]) {
    let d = w.peek(st.draft).unwrap_or_default();
    let base = w.peek(st.base).unwrap_or_default();
    let mut a = w.peek(st.affected).unwrap_or_default();
    for c in cmds {
        if (d.changed(&base, c) || !d.others(cmds, &c.id).is_empty()) && !a.contains(&c.id) {
            a.push(c.id.clone());
        }
    }
    w.set(st.affected, a);
}

/// The names of `ids`, joined.
fn names(cmds: &[CommandDef], ids: &[Arc<str>]) -> String {
    ids.iter().filter_map(|id| cmds.iter().find(|c| c.id == *id).map(|c| c.name.to_string())).collect::<Vec<_>>().join(", ")
}

/// Starts capturing a combination for `id` (SK29).
pub fn start_capture(w: &mut World, st: &EditorState, id: Arc<str>) {
    w.set(st.capturing, Some((id, None)));
    say(w, st, CAPTURE);
    screen::push(Request::CaptureKeys { item: st.item.get(), on: true });
}

fn end_capture(w: &mut World, st: &EditorState) {
    w.set(st.capturing, None);
    screen::push(Request::CaptureKeys { item: st.item.get(), on: false });
}

/// A key the Stage gave the capturing editor, with its modifiers (SK31–SK34): plain Escape cancels,
/// plain Enter validates a candidate; anything else is the candidate, tried on the draft at once.
pub fn capture(w: &mut World, st: &EditorState, m: &Model, chord: Chord) {
    let Some((id, cand)) = w.peek(st.capturing).flatten() else { return };
    if chord.mods == 0 && &*chord.key == "Escape" {
        end_capture(w, st);
        return say(w, st, CANCELLED);
    }
    if chord.mods == 0 && &*chord.key == "Enter" && cand.is_some() {
        return validate(w, st, m);
    }
    let cmds = w.peek(m.command_table).unwrap_or_default();
    let Some(cmd) = cmds.iter().find(|c| c.id == id).cloned() else { return };
    let mk = w.peek(st.draft).map(|d| d.mod_key).unwrap_or_default();
    if let Err(e) = keys::check(&chord, cmd.scope, cmd.mouse, mk) {
        w.set(st.capturing, Some((id, None)));
        return say(w, st, e);
    }
    let mut trial = w.peek(st.draft).unwrap_or_default();
    trial.set.insert(id.clone(), Some(chord.clone()));
    let others = trial.others(&cmds, &id);
    w.set(st.capturing, Some((id, Some(chord))));
    if others.is_empty() {
        say(w, st, REVIEW);
    } else {
        say(w, st, &format!("Combination also used by: {}. Validate to resolve these together in the draft.", names(&cmds, &others)));
    }
}

/// "Validate combination" (SK33): the candidate goes into the draft; with a conflict left, the
/// list shows the affected commands (SK27).
pub fn validate(w: &mut World, st: &EditorState, m: &Model) {
    let Some((id, Some(chord))) = w.peek(st.capturing).flatten() else { return };
    let mut d = w.peek(st.draft).unwrap_or_default();
    d.set.insert(id, Some(chord));
    w.set(st.draft, d.clone());
    end_capture(w, st);
    let cmds = w.peek(m.command_table).unwrap_or_default();
    mark_affected(w, st, &cmds);
    if !d.conflicts(&cmds).is_empty() {
        w.set(st.affected_only, true);
    }
    say(w, st, ADDED);
}

/// The draft's first problem, which keeps Save disabled (SK53, SK58).
pub fn problem(d: &Bindings, cmds: &[CommandDef]) -> Option<String> {
    for c in cmds {
        if let Some(ch) = d.of(c)
            && let Err(e) = keys::check(&ch, c.scope, c.mouse, d.mod_key)
        {
            return Some(format!("{}: {e}", c.name));
        }
        let o = d.others(cmds, &c.id);
        if !o.is_empty() {
            return Some(format!("{} has a conflicting shortcut: {}", c.name, names(cmds, &o)));
        }
    }
    None
}

fn filtered(w: &mut World, st: &EditorState, m: &Model) -> Vec<CommandDef> {
    let cmds = w.get(m.command_table);
    let d = w.get(st.draft);
    let q = w.get(st.search).to_lowercase();
    let only = w.get(st.affected_only);
    let affected = w.get(st.affected);
    cmds.into_iter()
        .filter(|c| {
            let combo = d.of(c).map_or_else(|| "Unbound".to_string(), |x| x.text());
            let hay = format!("{} {} {} {}", c.name, c.id, c.scope.label(), combo).to_lowercase();
            (q.is_empty() || hay.contains(&q)) && (!only || affected.contains(&c.id))
        })
        .collect()
}

/// The editor's rows under `page`.
pub fn editor(w: &mut World, page: NodeIdx, m: &Rc<Model>, st: &Rc<EditorState>, item: ItemId) {
    st.item.set(item);
    if w.peek(st.base).unwrap_or_default() == Bindings::default() {
        let active = w.peek(m.bindings).unwrap_or_default();
        st.begin(w, active);
    }
    look::paragraph(w, page, SMALL, MUTED, "Changes stay in this draft until Save. These scopes can overlap; duplicate combinations must be resolved. Text editing, Tab and Escape remain reserved in native controls.");
    let m1 = m.clone();
    look::value_label(w, page, LayoutStyle::default(), SMALL, MUTED, "Mod", move |w| format!("Mod is {}. Bindings are shared across workspaces.", w.with(m1.bindings, |b| b.mod_key.label())).into());
    let row = look::row(w, page, 6.0);
    let (s1, m1) = (st.clone(), m.clone());
    look::toggle(w, row, move |w| format!("Mod: {}", w.with(s1.draft, |d| d.mod_key.label())).into(), {
        let s = st.clone();
        move |w| {
            let mut d = w.peek(s.draft).unwrap_or_default();
            d.mod_key = if d.mod_key == ModKey::Super { ModKey::Alt } else { ModKey::Super };
            let cmds = w.peek(m1.command_table).unwrap_or_default();
            // A Mod that would make a binding invalid is refused with that binding's reason (SK46).
            if let Some(e) = cmds.iter().find_map(|c| d.of(c).and_then(|ch| keys::check(&ch, c.scope, c.mouse, d.mod_key).err())) {
                return say(w, &s, e);
            }
            w.set(s.draft, d);
            mark_affected(w, &s, &cmds);
            say(w, &s, MOD_CHANGED);
        }
    });
    let s = st.clone();
    look::button(w, row, "All / affected commands", move |w| {
        let v = w.peek(s.affected_only).unwrap_or(false);
        w.set(s.affected_only, !v);
    });
    let (s, m1) = (st.clone(), m.clone());
    look::button(w, row, "Restore all defaults in draft", move |w| {
        let mut d = w.peek(s.draft).unwrap_or_default();
        d.set.clear();
        w.set(s.draft, d);
        let cmds = w.peek(m1.command_table).unwrap_or_default();
        mark_affected(w, &s, &cmds);
        say(w, &s, ALL_DEFAULTS);
    });
    look::label(w, page, SMALL, MUTED, "Search commands or key combinations");
    let start = w.peek(st.search).unwrap_or_default();
    let search = look::input(w, page, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0), "Search command names, scopes or key combinations", &start, MAX_SEARCH);
    let s = st.clone();
    w.effect(move |w| {
        if let Some((t, _)) = w.field_value(search) {
            w.set(s.search, t);
        }
    });
    // The capture line and its buttons (SK14).
    let cap = look::column(w, page, 4.0);
    let (s, m1) = (st.clone(), m.clone());
    w.effect(move |w| {
        let Some((id, cand)) = w.get(s.capturing) else { return };
        let name = w.with(m1.command_table, |v| v.iter().find(|c| c.id == id).map(|c| c.name.clone())).unwrap_or_default();
        let shown = cand.as_ref().map_or_else(|| "press a key combination…".to_string(), Chord::text);
        look::label(w, cap, BODY, INK, &format!("{name}: {shown}"));
        let r = look::row(w, cap, 6.0);
        let (s2, m2) = (s.clone(), m1.clone());
        let v = look::button(w, r, "Validate combination", move |w| validate(w, &s2, &m2));
        if cand.is_none()
            && let Some(sem) = w.rows.semantics.get_mut(&v)
        {
            sem.disabled = true;
        }
        let s3 = s.clone();
        look::button(w, r, "Cancel capture", move |w| {
            end_capture(w, &s3);
            say(w, &s3, CANCELLED);
        });
    });
    // The status: the draft's problem, then the last message (SK53).
    let (s, m1) = (st.clone(), m.clone());
    look::status(w, page, "Shortcuts status", move |w| {
        let d = w.get(s.draft);
        let cmds = w.get(m1.command_table);
        let msg = w.get(s.message);
        let mut parts: Vec<String> = Vec::new();
        if w.get(m1.bindings) != w.get(s.base) {
            parts.push("Active bindings changed. Reload active bindings or Review the draft against the file.".into());
        } else if let Some(p) = problem(&d, &cmds) {
            parts.push(p);
        }
        if !msg.is_empty() {
            parts.push(msg.to_string());
        }
        let mut t = parts.join(" ");
        if w.get(s.affected_only) {
            t.push_str(" · showing affected commands");
        }
        t.into()
    });
    // The list: one row per command, only the rows in view built (05ac §7: a virtual list).
    let (s, m1) = (st.clone(), m.clone());
    let list_cmds: Memo<Vec<CommandDef>> = w.memo(move |w| filtered(w, &s, &m1));
    let (s, m1) = (st.clone(), m.clone());
    let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
        let row = w.owner_node(list, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fixed(ROW_H - 4.0)).pad(4.0).gap(2.0), Visual { fill: look::SURFACE, border: 1.0, border_colour: look::BORDER, radius: 4.0, shadow: None });
        let cmd = w.memo(move |w| {
            let i = w.get(index) as usize;
            w.read(list_cmds).get(i).cloned()
        });
        w.bound_label(row, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(SMALL, INK), move |w| w.read(cmd).map(|c| format!("{} · {}", c.name, c.scope.label())).unwrap_or_default().into());
        let line = look::row(w, row, 8.0);
        let s2 = s.clone();
        let combo = w.bound_label(line, LayoutStyle::default().pad(3.0), look::text(BODY, ACCENT), move |w| {
            let d = w.get(s2.draft);
            w.read(cmd).map(|c| d.of(&c).map_or_else(|| "Unbound".to_string(), |x| x.text())).unwrap_or_default().into()
        });
        let s3 = s.clone();
        look::make_button(w, combo, None, move |w| {
            if let Some(c) = w.untrack(|w| w.read(cmd)) {
                start_capture(w, &s3, c.id);
            }
        });
        let s4 = s.clone();
        w.effect(move |w| {
            let d = w.get(s4.draft);
            let name = w.read(cmd).map(|c| format!("Change {}: {}", c.name, d.of(&c).map_or_else(|| "Unbound".to_string(), |x| x.text())));
            if let Some(sem) = w.rows.semantics.get_mut(&combo) {
                sem.name = name.map(Arc::from);
            }
            w.sem_dirty.insert(combo);
        });
        let (s5, m5) = (s.clone(), m1.clone());
        look::button(w, line, "Unbind", move |w| {
            if let Some(c) = w.untrack(|w| w.read(cmd)) {
                let mut d = w.peek(s5.draft).unwrap_or_default();
                d.set.insert(c.id, None);
                w.set(s5.draft, d);
                let cmds = w.peek(m5.command_table).unwrap_or_default();
                mark_affected(w, &s5, &cmds);
                say(w, &s5, UNBOUND_MSG);
            }
        });
        let (s6, m6) = (s.clone(), m1.clone());
        look::button(w, line, "Restore default", move |w| {
            if let Some(c) = w.untrack(|w| w.read(cmd)) {
                let mut d = w.peek(s6.draft).unwrap_or_default();
                d.set.remove(&c.id);
                w.set(s6.draft, d);
                let cmds = w.peek(m6.command_table).unwrap_or_default();
                mark_affected(w, &s6, &cmds);
                say(w, &s6, DEFAULT_MSG);
            }
        });
        // "Conflicts with: …", or "Was … · changed in draft" (SK22).
        let (s7, m7) = (s.clone(), m1.clone());
        let note = w.bound_label(row, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(SMALL, MUTED), move |w| {
            let Some(c) = w.read(cmd) else { return Arc::from("") };
            let d = w.get(s7.draft);
            let cmds = w.get(m7.command_table);
            let o = d.others(&cmds, &c.id);
            if !o.is_empty() {
                return format!("Conflicts with: {}", names(&cmds, &o)).into();
            }
            let active = w.get(m7.bindings);
            if d.changed(&active, &c) {
                let was = active.of(&c).map_or_else(|| "Unbound".to_string(), |x| x.physical_text(active.mod_key));
                return format!("Was {was} · changed in draft").into();
            }
            Arc::from("")
        });
        w.semantics(note, Semantics { role: Role::Label, live: Some(Live::Polite), ..Default::default() });
        w.semantics(row, Semantics { role: Role::ListItem, ..Default::default() });
        row
    });
    let list = w.list(page, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fixed(360.0)), Visual::NONE, ListDef { count: 0, row_h: ROW_H, estimate: None }, build);
    w.semantics(list, Semantics { role: Role::List, name: Some("Commands".into()), ..Default::default() });
    w.effect(move |w| {
        let n = w.read(list_cmds).len() as u32;
        w.set_list_count(list, n);
    });
    // The footer (SK17): Save is refused while capturing or while a problem remains (SK58).
    let row = look::row(w, page, 6.0);
    let (s, m1) = (st.clone(), m.clone());
    look::button(w, row, "Save all changes", move |w| {
        if w.peek(s.capturing).flatten().is_some() {
            return say(w, &s, FINISH_CAPTURE);
        }
        let d = w.peek(s.draft).unwrap_or_default();
        let cmds = w.peek(m1.command_table).unwrap_or_default();
        if w.peek(m1.bindings) != w.peek(s.base) {
            return say(w, &s, "Active bindings changed. Reload active bindings or Review the draft against the file before saving.");
        }
        if let Some(p) = problem(&d, &cmds) {
            return say(w, &s, &p);
        }
        m1.push(Op::SaveBindings(d));
    });
    let (s, m1) = (st.clone(), m.clone());
    look::button(w, row, "Reload active bindings", move |w| {
        if w.peek(s.capturing).flatten().is_some() {
            return say(w, &s, "Validate or cancel the captured combination before reloading.");
        }
        let active = w.peek(m1.bindings).unwrap_or_default();
        s.begin(w, active);
        say(w, &s, RELOADED);
    });
    let (s, m1) = (st.clone(), m.clone());
    look::button(w, row, "Cancel draft", move |w| {
        end_capture(w, &s);
        let active = w.peek(m1.bindings).unwrap_or_default();
        s.begin(w, active);
        say(w, &s, "");
    });
}
