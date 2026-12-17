//! The reactive core (`02b` §4.1–4.2 "Reactive runtime", "Event boundaries"; `05e` §3, §10).
//!
//! - **Values name their readers.** A [`Signal`] keeps the list of computations that read it
//!   during their last run; a write marks exactly those.
//! - **Computations**: memos (derived values, pulled, cut off when equal), effects (closures)
//!   and bindings (a function pointer and four integers: no allocation, used by templates).
//!   Listeners and clean-ups also come as a function pointer and integers, for the same reason.
//! - **Turns.** [`RtExt::flush`] runs reactive turns until nothing is pending. In a turn every
//!   marked computation runs at most once and sees one consistent set of values: writes made
//!   while the turn propagates are deferred to the next turn (C2).
//! - **Scopes** own signals, computations, child scopes, listeners, rows and clean-ups.
//!   Disposing a scope disposes everything it owns, depth first (C5). A computation owns a
//!   scope for what it creates while running; that scope is disposed before each re-run.
//! - **Named events** are heard by every listener for the name in the emitter's event
//!   boundary, found by walking up from the emitter. Delivery is queued after the turn's
//!   propagation, never nested; a chain is cut after 16 hops (`05e` §10).
//!
//! The runtime is generic over the state it lives in (`W: Host`), so computations get
//! `&mut W` and can touch rows, the Record store and the text system directly.

use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::any::Any;
use std::marker::PhantomData;
use std::rc::Rc;

/// Rounds of one flush before the rest is left for the next Content turn (a cycle through
/// effects that write what they read would otherwise never end).
pub const MAX_ROUNDS: u32 = 64;
/// An event chain is cut after this many hops (`02b` §4.2).
pub const MAX_HOPS: u8 = 16;
/// Events queued between two quiet points. Listeners that re-emit the event they hear fan out
/// exponentially well inside the hop limit (N listeners: N^16 events); the budget bounds that
/// (DECISIONS.md C-05).
pub const MAX_EVENTS_PER_FLUSH: u32 = 4096;

macro_rules! id_type {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name {
            pub(crate) idx: u32,
            pub(crate) ver: u32,
        }
        impl $name {
            /// Index of the slot (stable while the handle is live).
            pub fn index(self) -> u32 {
                self.idx
            }
        }
    };
}

id_type!(
    /// A signal slot.
    SignalId
);
id_type!(
    /// A computation slot.
    CompId
);
id_type!(
    /// A scope slot.
    ScopeId
);
id_type!(
    /// A listener slot.
    ListenerId
);

/// A typed signal handle. Copy; reading a disposed signal is a programming error.
pub struct Signal<T> {
    pub id: SignalId,
    _t: PhantomData<fn() -> T>,
}

impl<T> Signal<T> {
    /// The typed handle of a signal kept by id (a template instance's locals): reading it with
    /// another type than it was made with panics, as any mistyped read does.
    pub(crate) fn from_id(id: SignalId) -> Self {
        Signal {
            id,
            _t: PhantomData,
        }
    }
}

impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Signal<T> {}
impl<T> std::fmt::Debug for Signal<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Signal({}:{})", self.id.idx, self.id.ver)
    }
}
impl<T> PartialEq for Signal<T> {
    fn eq(&self, o: &Self) -> bool {
        self.id == o.id
    }
}

/// A typed memo handle.
pub struct Memo<T> {
    pub id: CompId,
    _t: PhantomData<fn() -> T>,
}

impl<T> Clone for Memo<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Memo<T> {}
impl<T> std::fmt::Debug for Memo<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Memo({}:{})", self.id.idx, self.id.ver)
    }
}

/// An interned event name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EventName(pub u32);

/// A queued event (`02b` §4.1 `EventMsg`).
#[derive(Clone)]
pub struct EventMsg {
    pub name: EventName,
    pub payload: Rc<dyn Any>,
    pub origin: ScopeId,
    /// A point-to-point event never reaches a different placement.
    pub target: Option<u32>,
    pub hop: u8,
}

impl std::fmt::Debug for EventMsg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventMsg")
            .field("name", &self.name)
            .field("origin", &self.origin)
            .field("hop", &self.hop)
            .finish_non_exhaustive()
    }
}

/// Which names a scope is an event boundary for (`05e` §10: up to 64 names per item).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Boundary {
    All,
    Names(SmallVec<[EventName; 4]>),
}

impl Boundary {
    fn covers(&self, n: EventName) -> bool {
        match self {
            Boundary::All => true,
            Boundary::Names(v) => v.contains(&n),
        }
    }
}

/// The state the runtime lives in.
pub trait Host: Sized + 'static {
    fn rt(&mut self) -> &mut Rt<Self>;
    fn rt_ref(&self) -> &Rt<Self>;
    /// Hosts with spatial event boundaries recheck them at delivery time.
    fn allows_delivery(&self, _from: Option<u32>, _to: Option<u32>) -> bool {
        true
    }
    /// A row owned by a scope that is being disposed (`02b` C5).
    fn release_node(&mut self, _node: u32) {}
}

struct Slab<T> {
    slots: Vec<(u32, Option<T>)>,
    free: Vec<u32>,
    live: usize,
}

impl<T> Slab<T> {
    fn new() -> Self {
        Slab {
            slots: Vec::new(),
            free: Vec::new(),
            live: 0,
        }
    }

    fn insert(&mut self, v: T) -> (u32, u32) {
        self.live += 1;
        if let Some(i) = self.free.pop() {
            let s = &mut self.slots[i as usize];
            s.1 = Some(v);
            (i, s.0)
        } else {
            self.slots.push((0, Some(v)));
            ((self.slots.len() - 1) as u32, 0)
        }
    }

    #[inline]
    fn get(&self, idx: u32, ver: u32) -> Option<&T> {
        match self.slots.get(idx as usize) {
            Some((g, Some(v))) if *g == ver => Some(v),
            _ => None,
        }
    }

    #[inline]
    fn get_mut(&mut self, idx: u32, ver: u32) -> Option<&mut T> {
        match self.slots.get_mut(idx as usize) {
            Some((g, Some(v))) if *g == ver => Some(v),
            _ => None,
        }
    }

    fn remove(&mut self, idx: u32, ver: u32) -> Option<T> {
        let s = self.slots.get_mut(idx as usize)?;
        if s.0 != ver || s.1.is_none() {
            return None;
        }
        s.0 = s.0.wrapping_add(1);
        self.free.push(idx);
        self.live -= 1;
        s.1.take()
    }
}

/// A source a computation read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Src {
    Signal(SignalId),
    Memo(CompId),
}

struct SignalSlot {
    value: Box<dyn Any>,
    version: u64,
    subs: SmallVec<[CompId; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Clean,
    Check,
    Dirty,
}

type EffectFn<W> = Box<dyn FnMut(&mut W)>;
type MemoFn<W> = Box<dyn FnMut(&mut W, &mut Option<Box<dyn Any>>) -> bool>;
/// A binding: a function pointer and four integers (no allocation).
pub type BindFn<W> = fn(&mut W, [u32; 4]);

enum Body<W> {
    Effect(Option<EffectFn<W>>),
    Bind(BindFn<W>, [u32; 4]),
    Memo {
        f: Option<MemoFn<W>>,
        value: Option<Box<dyn Any>>,
        version: u64,
        subs: SmallVec<[CompId; 2]>,
    },
}

struct CompSlot<W> {
    body: Body<W>,
    state: State,
    deps: SmallVec<[Src; 4]>,
    scope: ScopeId,
    /// Scope for what the computation creates while running; disposed before each re-run.
    owned: Option<ScopeId>,
    depth: u32,
    order: u64,
    ran_turn: u64,
    queued: bool,
    running: bool,
}

/// What a scope owns besides signals, computations and child scopes.
enum Owned<W> {
    Node(u32),
    Cleanup(Box<dyn FnOnce(&mut W)>),
    /// A clean-up as a function pointer and an integer (no allocation).
    CleanupFn(fn(&mut W, u32), u32),
}

struct ScopeSlot<W> {
    item: Option<u32>,
    parent: Option<ScopeId>,
    /// Where event-boundary walks continue (an item's group or workspace); `parent` if `None`.
    event_parent: Option<ScopeId>,
    depth: u32,
    children: Vec<ScopeId>,
    signals: Vec<SignalId>,
    comps: Vec<CompId>,
    listeners: Vec<ListenerId>,
    owned: Vec<Owned<W>>,
    boundary: Option<Boundary>,
}

type ListenFn<W> = Box<dyn FnMut(&mut W, &EventMsg)>;
/// A listener as a function pointer and four integers (no allocation, used by templates).
pub type ListenBindFn<W> = fn(&mut W, &EventMsg, [u32; 4]);

enum Listen<W> {
    /// Taken out while it runs.
    Fn(Option<ListenFn<W>>),
    Bind(ListenBindFn<W>, [u32; 4]),
}

struct ListenerSlot<W> {
    item: Option<u32>,
    name: EventName,
    owner: ScopeId,
    action: Listen<W>,
}

struct Tracking {
    comp: CompId,
    deps: SmallVec<[Src; 4]>,
}

enum Deferred {
    Write(SignalId, Box<dyn Any>, fn(&dyn Any, &dyn Any) -> bool),
    Notify(SignalId),
}

/// Counters for tests and the per-turn records (`02a` §3.6: count computations per turn).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RtStats {
    pub turns: u64,
    pub runs: u64,
    pub runs_last_flush: u64,
    pub events_delivered: u64,
    pub events_dropped: u64,
    pub rounds_overflowed: u64,
    /// A computation was asked to run twice in one turn (must stay 0).
    pub double_runs: u64,
}

/// Counts of live slots: all zero after disposing the root (`02b` §4.6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiveCounts {
    pub signals: usize,
    pub comps: usize,
    pub scopes: usize,
    pub listeners: usize,
}

/// The reactive runtime.
pub struct Rt<W> {
    signals: Slab<SignalSlot>,
    comps: Slab<CompSlot<W>>,
    scopes: Slab<ScopeSlot<W>>,
    listeners: Slab<ListenerSlot<W>>,
    /// Name → candidates. Resolve boundaries at delivery after a move or regroup.
    index: FxHashMap<EventName, SmallVec<[ListenerId; 2]>>,
    names: FxHashMap<Box<str>, EventName>,
    root: ScopeId,
    queue: Vec<CompId>,
    events: Vec<EventMsg>,
    deferred: Vec<Deferred>,
    tracking: Option<Tracking>,
    owner: ScopeId,
    /// The computation running, whose owned scope new things go into.
    owner_comp: Option<CompId>,
    propagating: bool,
    hop: u8,
    /// Events queued since the last quiet point.
    emitted: u32,
    turn: u64,
    order: u64,
    pub stats: RtStats,
    /// Called with (computation, turn) on every run; tests use it to count runs.
    pub on_run: Option<Box<dyn FnMut(CompId, u64)>>,
}

impl<W: Host> Default for Rt<W> {
    fn default() -> Self {
        Self::new()
    }
}

impl<W: Host> Rt<W> {
    pub fn new() -> Self {
        let mut scopes = Slab::new();
        let (idx, ver) = scopes.insert(ScopeSlot {
            item: None,
            parent: None,
            event_parent: None,
            depth: 0,
            children: Vec::new(),
            signals: Vec::new(),
            comps: Vec::new(),
            listeners: Vec::new(),
            owned: Vec::new(),
            boundary: Some(Boundary::All),
        });
        let root = ScopeId { idx, ver };
        Rt {
            signals: Slab::new(),
            comps: Slab::new(),
            scopes,
            listeners: Slab::new(),
            index: FxHashMap::default(),
            names: FxHashMap::default(),
            root,
            queue: Vec::new(),
            events: Vec::new(),
            deferred: Vec::new(),
            tracking: None,
            owner: root,
            owner_comp: None,
            propagating: false,
            hop: 0,
            emitted: 0,
            turn: 0,
            order: 0,
            stats: RtStats::default(),
            on_run: None,
        }
    }

    /// The root scope: the canvas, a boundary for every name.
    pub fn root(&self) -> ScopeId {
        self.root
    }

    /// The current turn number.
    pub fn turn(&self) -> u64 {
        self.turn
    }

    /// Live slots of every kind.
    pub fn live(&self) -> LiveCounts {
        LiveCounts {
            signals: self.signals.live,
            comps: self.comps.live,
            scopes: self.scopes.live,
            listeners: self.listeners.live,
        }
    }

    /// Scope that owns the executing callback. Reading it never creates a child scope.
    pub(crate) fn executing_scope(&self) -> ScopeId {
        self.owner_comp
            .and_then(|c| self.comps.get(c.idx, c.ver))
            .map_or(self.owner, |c| c.scope)
    }

    pub(crate) fn parent_scope(&self, scope: ScopeId) -> Option<ScopeId> {
        self.scopes.get(scope.idx, scope.ver)?.parent
    }

    pub fn scope_alive(&self, s: ScopeId) -> bool {
        self.scopes.get(s.idx, s.ver).is_some()
    }

    pub fn signal_alive(&self, s: SignalId) -> bool {
        self.signals.get(s.idx, s.ver).is_some()
    }

    pub fn comp_alive(&self, c: CompId) -> bool {
        self.comps.get(c.idx, c.ver).is_some()
    }

    /// The computations that read `s` in their last run.
    pub fn readers(&self, s: SignalId) -> &[CompId] {
        self.signals.get(s.idx, s.ver).map_or(&[], |sl| &sl.subs)
    }

    /// Whether anything is waiting for a flush.
    pub fn pending(&self) -> bool {
        !self.queue.is_empty() || !self.events.is_empty() || !self.deferred.is_empty()
    }

    /// Interns an event name.
    pub fn event_name(&mut self, name: &str) -> EventName {
        if let Some(&n) = self.names.get(name) {
            return n;
        }
        let n = EventName(self.names.len() as u32);
        self.names.insert(name.into(), n);
        n
    }

    /// The scope new things are created in.
    fn current_scope(&mut self) -> ScopeId {
        if let Some(c) = self.owner_comp {
            let Some(slot) = self.comps.get(c.idx, c.ver) else {
                return self.owner;
            };
            if let Some(s) = slot.owned {
                return s;
            }
            let parent = slot.scope;
            let s = self.new_scope(parent);
            if let Some(slot) = self.comps.get_mut(c.idx, c.ver) {
                slot.owned = Some(s);
            }
            return s;
        }
        self.owner
    }

    pub(crate) fn mark_item(&mut self, scope: ScopeId, item: u32) {
        if let Some(slot) = self.scopes.get_mut(scope.idx, scope.ver) {
            slot.item = Some(item);
        }
    }

    fn new_scope(&mut self, parent: ScopeId) -> ScopeId {
        let depth = self
            .scopes
            .get(parent.idx, parent.ver)
            .map_or(0, |p| p.depth + 1);
        let item = self.scopes.get(parent.idx, parent.ver).and_then(|p| p.item);
        let (idx, ver) = self.scopes.insert(ScopeSlot {
            item,
            parent: Some(parent),
            event_parent: None,
            depth,
            children: Vec::new(),
            signals: Vec::new(),
            comps: Vec::new(),
            listeners: Vec::new(),
            owned: Vec::new(),
            boundary: None,
        });
        let id = ScopeId { idx, ver };
        if let Some(p) = self.scopes.get_mut(parent.idx, parent.ver) {
            p.children.push(id);
        }
        id
    }

    fn track(&mut self, src: Src) {
        if let Some(t) = &mut self.tracking
            && !t.deps.contains(&src)
        {
            t.deps.push(src);
        }
    }

    fn enqueue(&mut self, c: CompId) {
        if let Some(slot) = self.comps.get_mut(c.idx, c.ver)
            && !slot.queued
        {
            slot.queued = true;
            self.queue.push(c);
        }
    }

    /// A source changed: its direct readers become Dirty (`02b` §4.2 `set`).
    fn mark_subs_dirty(&mut self, subs: &[CompId]) {
        for &c in subs {
            self.mark_dirty(c);
        }
    }

    fn mark_dirty(&mut self, c: CompId) {
        let Some(slot) = self.comps.get_mut(c.idx, c.ver) else {
            return;
        };
        if slot.state == State::Dirty {
            return;
        }
        let was_clean = slot.state == State::Clean;
        slot.state = State::Dirty;
        match &slot.body {
            Body::Memo { subs, .. } => {
                if was_clean {
                    let subs = subs.clone();
                    for s in subs {
                        self.mark_check(s);
                    }
                }
            }
            _ => self.enqueue(c),
        }
    }

    fn mark_check(&mut self, c: CompId) {
        let Some(slot) = self.comps.get_mut(c.idx, c.ver) else {
            return;
        };
        if slot.state != State::Clean {
            return;
        }
        slot.state = State::Check;
        match &slot.body {
            Body::Memo { subs, .. } => {
                let subs = subs.clone();
                for s in subs {
                    self.mark_check(s);
                }
            }
            _ => self.enqueue(c),
        }
    }

    /// Applies one write now. Returns whether the value changed.
    fn apply_write(
        &mut self,
        s: SignalId,
        v: Box<dyn Any>,
        eq: fn(&dyn Any, &dyn Any) -> bool,
    ) -> bool {
        let Some(slot) = self.signals.get_mut(s.idx, s.ver) else {
            return false;
        };
        if eq(&*slot.value, &*v) {
            return false;
        }
        slot.value = v;
        slot.version += 1;
        let subs = slot.subs.clone();
        self.mark_subs_dirty(&subs);
        true
    }

    /// Marks a signal's readers as if its value had changed.
    fn apply_notify(&mut self, s: SignalId) {
        let Some(slot) = self.signals.get_mut(s.idx, s.ver) else {
            return;
        };
        slot.version += 1;
        let subs = slot.subs.clone();
        self.mark_subs_dirty(&subs);
    }

    fn subs_of_mut(&mut self, src: Src) -> Option<&mut SmallVec<[CompId; 2]>> {
        match src {
            Src::Signal(s) => self.signals.get_mut(s.idx, s.ver).map(|sl| &mut sl.subs),
            Src::Memo(c) => match self.comps.get_mut(c.idx, c.ver) {
                Some(CompSlot {
                    body: Body::Memo { subs, .. },
                    ..
                }) => Some(subs),
                _ => None,
            },
        }
    }

    /// Replaces `c`'s dependencies with `new`, editing only the sources that changed.
    fn set_deps(&mut self, c: CompId, new: SmallVec<[Src; 4]>) {
        let Some(slot) = self.comps.get_mut(c.idx, c.ver) else {
            return;
        };
        let old = std::mem::replace(&mut slot.deps, new.clone());
        if old == new {
            return;
        }
        for d in &old {
            if !new.contains(d)
                && let Some(subs) = self.subs_of_mut(*d)
                && let Some(i) = subs.iter().position(|x| *x == c)
            {
                subs.swap_remove(i);
            }
        }
        for d in &new {
            if !old.contains(d)
                && let Some(subs) = self.subs_of_mut(*d)
                && !subs.contains(&c)
            {
                subs.push(c);
            }
        }
    }
}

fn eq_as<T: PartialEq + 'static>(a: &dyn Any, b: &dyn Any) -> bool {
    match (a.downcast_ref::<T>(), b.downcast_ref::<T>()) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn never_eq(_: &dyn Any, _: &dyn Any) -> bool {
    false
}

/// The reactive operations, available on every host.
pub trait RtExt: Host {
    /// A new signal owned by the current scope.
    fn signal<T: 'static>(&mut self, v: T) -> Signal<T> {
        let rt = self.rt();
        let scope = rt.current_scope();
        let (idx, ver) = rt.signals.insert(SignalSlot {
            value: Box::new(v),
            version: 0,
            subs: SmallVec::new(),
        });
        let id = SignalId { idx, ver };
        if let Some(s) = rt.scopes.get_mut(scope.idx, scope.ver) {
            s.signals.push(id);
        }
        Signal {
            id,
            _t: PhantomData,
        }
    }

    /// Reads a signal, tracking it when a computation is running.
    fn get<T: Clone + 'static>(&mut self, s: Signal<T>) -> T {
        self.with(s, T::clone)
    }

    /// Reads a signal by reference, tracking it.
    fn with<T: 'static, R>(&mut self, s: Signal<T>, f: impl FnOnce(&T) -> R) -> R {
        let rt = self.rt();
        rt.track(Src::Signal(s.id));
        let slot = rt
            .signals
            .get(s.id.idx, s.id.ver)
            .unwrap_or_else(|| panic!("read of a disposed signal {s:?}"));
        f(slot
            .value
            .downcast_ref::<T>()
            .expect("signal read with the wrong type"))
    }

    /// Reads a signal without tracking it.
    fn peek<T: Clone + 'static>(&self, s: Signal<T>) -> Option<T> {
        self.rt_ref()
            .signals
            .get(s.id.idx, s.id.ver)
            .and_then(|sl| sl.value.downcast_ref::<T>().cloned())
    }

    /// Writes a signal. An equal value changes nothing. During propagation the write is
    /// deferred to the next turn, so this turn stays consistent (C2).
    fn set<T: PartialEq + 'static>(&mut self, s: Signal<T>, v: T) {
        let rt = self.rt();
        if rt.propagating {
            rt.deferred
                .push(Deferred::Write(s.id, Box::new(v), eq_as::<T>));
        } else {
            rt.apply_write(s.id, Box::new(v), eq_as::<T>);
        }
    }

    /// Writes a signal and always notifies its readers (for values without equality).
    fn set_always<T: 'static>(&mut self, s: Signal<T>, v: T) {
        let rt = self.rt();
        if rt.propagating {
            rt.deferred
                .push(Deferred::Write(s.id, Box::new(v), never_eq));
        } else {
            rt.apply_write(s.id, Box::new(v), never_eq);
        }
    }

    /// Marks a signal's readers as if it had changed (a store cell whose value lives outside).
    fn notify(&mut self, s: SignalId) {
        let rt = self.rt();
        if rt.propagating {
            rt.deferred.push(Deferred::Notify(s));
        } else {
            rt.apply_notify(s);
        }
    }

    /// Tracks a signal without reading its value.
    fn track_signal(&mut self, s: SignalId) {
        self.rt().track(Src::Signal(s));
    }

    /// Runs `f` without tracking what it reads.
    fn untrack<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = self.rt().tracking.take();
        let r = f(self);
        self.rt().tracking = saved;
        r
    }

    /// A derived value: pulled when read, recomputed at most once per turn, and its readers
    /// are not marked when the new value equals the old one.
    fn memo<T: PartialEq + 'static>(
        &mut self,
        mut f: impl FnMut(&mut Self) -> T + 'static,
    ) -> Memo<T> {
        let body: MemoFn<Self> = Box::new(
            move |w: &mut Self, slot: &mut Option<Box<dyn Any>>| -> bool {
                let new = f(w);
                match slot {
                    Some(old) => {
                        let old = old.downcast_mut::<T>().expect("memo type");
                        if *old == new {
                            false
                        } else {
                            *old = new;
                            true
                        }
                    }
                    None => {
                        *slot = Some(Box::new(new));
                        true
                    }
                }
            },
        );
        let id = create_comp(
            self,
            Body::Memo {
                f: Some(body),
                value: None,
                version: 0,
                subs: SmallVec::new(),
            },
        );
        if let Some(slot) = self.rt().comps.get_mut(id.idx, id.ver) {
            slot.state = State::Dirty;
        }
        Memo {
            id,
            _t: PhantomData,
        }
    }

    /// Reads a memo, bringing it up to date first, and tracks it.
    fn read<T: Clone + 'static>(&mut self, m: Memo<T>) -> T {
        update_if_necessary(self, m.id);
        let rt = self.rt();
        rt.track(Src::Memo(m.id));
        match rt.comps.get(m.id.idx, m.id.ver) {
            Some(CompSlot {
                body: Body::Memo { value: Some(v), .. },
                ..
            }) => v
                .downcast_ref::<T>()
                .expect("memo read with the wrong type")
                .clone(),
            _ => panic!("read of a disposed memo {m:?}"),
        }
    }

    /// An effect: runs now, and again in the turn after anything it read changes.
    fn effect(&mut self, f: impl FnMut(&mut Self) + 'static) -> CompId {
        let id = create_comp(self, Body::Effect(Some(Box::new(f))));
        run_comp(self, id);
        id
    }

    /// A binding: like an effect, as a function pointer with four integers (no allocation).
    fn bind(&mut self, f: BindFn<Self>, args: [u32; 4]) -> CompId {
        let id = create_comp(self, Body::Bind(f, args));
        run_comp(self, id);
        id
    }

    /// Runs `f` inside a new child scope of the current scope.
    fn scope<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> (ScopeId, R) {
        let rt = self.rt();
        let parent = rt.current_scope();
        let s = rt.new_scope(parent);
        let r = self.within(s, f);
        (s, r)
    }

    /// A new child scope of `parent`, empty.
    fn new_scope_in(&mut self, parent: ScopeId) -> ScopeId {
        self.rt().new_scope(parent)
    }

    /// Runs `f` with `s` as the scope new things are created in.
    fn within<R>(&mut self, s: ScopeId, f: impl FnOnce(&mut Self) -> R) -> R {
        let rt = self.rt();
        let saved = (rt.owner, rt.owner_comp.take());
        rt.owner = s;
        let r = f(self);
        let rt = self.rt();
        rt.owner = saved.0;
        rt.owner_comp = saved.1;
        r
    }

    /// The scope new things are created in.
    fn current_scope(&mut self) -> ScopeId {
        self.rt().current_scope()
    }

    /// Records that `node` belongs to the current scope.
    fn own_node(&mut self, node: u32) {
        let rt = self.rt();
        let s = rt.current_scope();
        if let Some(sl) = rt.scopes.get_mut(s.idx, s.ver) {
            sl.owned.push(Owned::Node(node));
        }
    }

    /// Records that `node` belongs to scope `s`.
    fn own_node_in(&mut self, s: ScopeId, node: u32) {
        if let Some(sl) = self.rt().scopes.get_mut(s.idx, s.ver) {
            sl.owned.push(Owned::Node(node));
        }
    }

    /// Runs `f` when the current scope is disposed.
    fn on_cleanup(&mut self, f: impl FnOnce(&mut Self) + 'static) {
        let rt = self.rt();
        let s = rt.current_scope();
        if let Some(sl) = rt.scopes.get_mut(s.idx, s.ver) {
            sl.owned.push(Owned::Cleanup(Box::new(f)));
        }
    }

    /// Runs `f(arg)` when the current scope is disposed: a clean-up with no allocation.
    fn on_cleanup_fn(&mut self, f: fn(&mut Self, u32), arg: u32) {
        let rt = self.rt();
        let s = rt.current_scope();
        if let Some(sl) = rt.scopes.get_mut(s.idx, s.ver) {
            sl.owned.push(Owned::CleanupFn(f, arg));
        }
    }

    /// Disposes a scope and everything it owns, children first (C5).
    fn dispose(&mut self, s: ScopeId) {
        dispose_scope(self, s, true);
    }

    /// Disposes what a scope owns but keeps the scope.
    fn clear_scope(&mut self, s: ScopeId) {
        dispose_scope(self, s, false);
    }

    /// Makes `s` an event boundary for `b` (or for nothing).
    fn set_boundary(&mut self, s: ScopeId, b: Option<Boundary>) {
        if let Some(sl) = self.rt().scopes.get_mut(s.idx, s.ver) {
            sl.boundary = b;
        }
    }

    /// Sets where event-boundary walks continue from `s` (its group or workspace).
    fn set_event_parent(&mut self, s: ScopeId, p: Option<ScopeId>) {
        if let Some(sl) = self.rt().scopes.get_mut(s.idx, s.ver) {
            sl.event_parent = p;
        }
    }

    /// Listens for `name` in the event boundary of the current scope; removed when the current
    /// scope is disposed.
    fn listen(
        &mut self,
        name: EventName,
        action: impl FnMut(&mut Self, &EventMsg) + 'static,
    ) -> ListenerId {
        add_listener(self, name, Listen::Fn(Some(Box::new(action))))
    }

    /// Like [`RtExt::listen`], as a function pointer with four integers (no allocation).
    fn listen_bind(
        &mut self,
        name: EventName,
        f: ListenBindFn<Self>,
        args: [u32; 4],
    ) -> ListenerId {
        add_listener(self, name, Listen::Bind(f, args))
    }

    /// Emits a named event from scope `from`. Delivered after the current turn's propagation,
    /// to the listeners of the nearest boundary for `name`; never nested.
    fn emit(&mut self, from: ScopeId, name: EventName, payload: Rc<dyn Any>) {
        self.emit_to(from, name, payload, None);
    }

    fn emit_to(
        &mut self,
        from: ScopeId,
        name: EventName,
        payload: Rc<dyn Any>,
        target: Option<u32>,
    ) {
        let rt = self.rt();
        let hop = rt.hop.saturating_add(1);
        if hop > MAX_HOPS || rt.emitted >= MAX_EVENTS_PER_FLUSH {
            rt.stats.events_dropped += 1;
            return;
        }
        rt.emitted += 1;
        rt.events.push(EventMsg {
            name,
            payload,
            origin: from,
            target,
            hop,
        });
    }

    /// Runs reactive turns until nothing is pending (`02b` §4.2 `flush`). Each turn: apply the
    /// writes deferred by the previous turn, run every marked computation at most once in scope
    /// order (parents first), then deliver the queued events.
    fn flush(&mut self) -> u64 {
        let runs0 = self.rt_ref().stats.runs;
        let mut round = 0u32;
        loop {
            let rt = self.rt();
            for d in std::mem::take(&mut rt.deferred) {
                match d {
                    Deferred::Write(s, v, eq) => {
                        rt.apply_write(s, v, eq);
                    }
                    Deferred::Notify(s) => rt.apply_notify(s),
                }
            }
            if rt.queue.is_empty() && rt.events.is_empty() {
                break;
            }
            if round == MAX_ROUNDS {
                rt.stats.rounds_overflowed += 1;
                break;
            }
            round += 1;
            rt.turn += 1;
            rt.stats.turns += 1;
            rt.propagating = true;
            let mut q = std::mem::take(&mut rt.queue);
            q.sort_by_key(|c| {
                rt.comps
                    .get(c.idx, c.ver)
                    .map_or((u32::MAX, u64::MAX), |s| (s.depth, s.order))
            });
            for &c in &q {
                if let Some(slot) = self.rt().comps.get_mut(c.idx, c.ver) {
                    slot.queued = false;
                }
            }
            for c in q {
                update_if_necessary(self, c);
            }
            let rt = self.rt();
            rt.propagating = false;
            let events = std::mem::take(&mut rt.events);
            for msg in events {
                deliver(self, &msg);
            }
        }
        let rt = self.rt();
        rt.emitted = 0;
        rt.stats.runs_last_flush = rt.stats.runs - runs0;
        rt.stats.runs_last_flush
    }
}

impl<W: Host> RtExt for W {}

fn add_listener<W: Host>(w: &mut W, name: EventName, action: Listen<W>) -> ListenerId {
    let rt = w.rt();
    let owner = rt.current_scope();
    let item = rt.scopes.get(owner.idx, owner.ver).and_then(|s| s.item);
    let (idx, ver) = rt.listeners.insert(ListenerSlot {
        item,
        name,
        owner,
        action,
    });
    let id = ListenerId { idx, ver };
    rt.index.entry(name).or_default().push(id);
    if let Some(sl) = rt.scopes.get_mut(owner.idx, owner.ver) {
        sl.listeners.push(id);
    }
    id
}

fn find_boundary<W>(rt: &Rt<W>, from: ScopeId, name: EventName) -> ScopeId {
    let mut s = from;
    loop {
        let Some(sl) = rt.scopes.get(s.idx, s.ver) else {
            return rt.root;
        };
        if sl.boundary.as_ref().is_some_and(|b| b.covers(name)) {
            return s;
        }
        match sl.event_parent.or(sl.parent) {
            Some(p) => s = p,
            None => return rt.root,
        }
    }
}

fn deliver<W: Host>(w: &mut W, msg: &EventMsg) {
    let rt = w.rt();
    let Some(list) = rt.index.get(&msg.name) else {
        return;
    };
    let list = list.clone();
    let saved_hop = rt.hop;
    rt.hop = msg.hop;
    for l in list {
        let rt = w.rt_ref();
        let Some(source) = rt.scopes.get(msg.origin.idx, msg.origin.ver) else {
            break;
        };
        let Some(receiver) = rt.listeners.get(l.idx, l.ver) else {
            continue;
        };
        if msg.target.is_some() && msg.target != receiver.item
            // Regrouping can change either event parent after registration.
            || find_boundary(rt, msg.origin, msg.name) != find_boundary(rt, receiver.owner, msg.name)
            || !w.allows_delivery(source.item, receiver.item)
        {
            continue;
        }
        let rt = w.rt();
        let Some(slot) = rt.listeners.get_mut(l.idx, l.ver) else {
            continue;
        };
        let mut action = match &mut slot.action {
            Listen::Bind(f, args) => {
                let (f, args) = (*f, *args);
                rt.stats.events_delivered += 1;
                f(w, msg, args);
                continue;
            }
            Listen::Fn(action) => match action.take() {
                Some(a) => a,
                None => continue,
            },
        };
        rt.stats.events_delivered += 1;
        action(w, msg);
        if let Some(slot) = w.rt().listeners.get_mut(l.idx, l.ver)
            && let Listen::Fn(a) = &mut slot.action
        {
            *a = Some(action);
        }
    }
    w.rt().hop = saved_hop;
}

fn create_comp<W: Host>(w: &mut W, body: Body<W>) -> CompId {
    let rt = w.rt();
    let scope = rt.current_scope();
    let depth = rt.scopes.get(scope.idx, scope.ver).map_or(0, |s| s.depth);
    rt.order += 1;
    let order = rt.order;
    let (idx, ver) = rt.comps.insert(CompSlot {
        body,
        state: State::Clean,
        deps: SmallVec::new(),
        scope,
        owned: None,
        depth,
        order,
        ran_turn: u64::MAX,
        queued: false,
        running: false,
    });
    let id = CompId { idx, ver };
    if let Some(s) = rt.scopes.get_mut(scope.idx, scope.ver) {
        s.comps.push(id);
    }
    id
}

/// Brings a computation up to date (`02b` §4.2 `update_if_necessary`).
fn update_if_necessary<W: Host>(w: &mut W, c: CompId) {
    let rt = w.rt();
    let Some(slot) = rt.comps.get(c.idx, c.ver) else {
        return;
    };
    if slot.running {
        return;
    }
    if slot.state == State::Check {
        let deps = slot.deps.clone();
        for d in deps {
            if let Src::Memo(m) = d {
                update_if_necessary(w, m);
                match w.rt().comps.get(c.idx, c.ver) {
                    Some(s) if s.state == State::Dirty => break,
                    Some(_) => {}
                    None => return,
                }
            }
        }
    }
    let rt = w.rt();
    let Some(slot) = rt.comps.get_mut(c.idx, c.ver) else {
        return;
    };
    match slot.state {
        State::Dirty => run_comp(w, c),
        State::Check => slot.state = State::Clean,
        State::Clean => {}
    }
}

/// Runs a computation once, tracking what it reads.
fn run_comp<W: Host>(w: &mut W, c: CompId) {
    let rt = w.rt();
    let turn = rt.turn;
    let Some(slot) = rt.comps.get_mut(c.idx, c.ver) else {
        return;
    };
    if slot.ran_turn == turn && rt.propagating {
        rt.stats.double_runs += 1;
    }
    slot.ran_turn = turn;
    slot.state = State::Clean;
    slot.running = true;
    let owned = slot.owned.take();
    if let Some(s) = owned {
        dispose_scope(w, s, true);
    }
    let rt = w.rt();
    let Some(slot) = rt.comps.get_mut(c.idx, c.ver) else {
        return;
    };
    enum Taken<W> {
        Effect(EffectFn<W>),
        Bind(BindFn<W>, [u32; 4]),
        Memo(MemoFn<W>, Option<Box<dyn Any>>),
        None,
    }
    let taken = match &mut slot.body {
        Body::Effect(f) => f.take().map_or(Taken::None, Taken::Effect),
        Body::Bind(f, a) => Taken::Bind(*f, *a),
        Body::Memo { f, value, .. } => match f.take() {
            Some(f) => Taken::Memo(f, value.take()),
            None => Taken::None,
        },
    };
    rt.stats.runs += 1;
    if let Some(cb) = &mut rt.on_run {
        cb(c, turn);
    }
    let saved_tracking = rt.tracking.replace(Tracking {
        comp: c,
        deps: SmallVec::new(),
    });
    let saved_owner = rt.owner_comp.replace(c);
    let mut changed = false;
    let taken = match taken {
        Taken::Effect(mut f) => {
            f(w);
            Taken::Effect(f)
        }
        Taken::Bind(f, a) => {
            f(w, a);
            Taken::None
        }
        Taken::Memo(mut f, mut value) => {
            changed = f(w, &mut value);
            Taken::Memo(f, value)
        }
        Taken::None => Taken::None,
    };
    let rt = w.rt();
    rt.owner_comp = saved_owner;
    let tracking = std::mem::replace(&mut rt.tracking, saved_tracking);
    debug_assert!(tracking.as_ref().is_none_or(|t| t.comp == c));
    let deps = tracking.map(|t| t.deps).unwrap_or_default();
    let Some(slot) = rt.comps.get_mut(c.idx, c.ver) else {
        return;
    };
    slot.running = false;
    let mut memo_subs = None;
    match (&mut slot.body, taken) {
        (Body::Effect(f), Taken::Effect(g)) => *f = Some(g),
        (
            Body::Memo {
                f,
                value,
                version,
                subs,
            },
            Taken::Memo(g, v),
        ) => {
            *f = Some(g);
            *value = v;
            if changed {
                *version += 1;
                memo_subs = Some(subs.clone());
            }
        }
        _ => {}
    }
    rt.set_deps(c, deps);
    if let Some(subs) = memo_subs {
        for s in subs {
            if let Some(sl) = rt.comps.get_mut(s.idx, s.ver)
                && sl.state != State::Dirty
                && !sl.running
            {
                let is_memo = matches!(sl.body, Body::Memo { .. });
                sl.state = State::Dirty;
                if !is_memo {
                    rt.enqueue(s);
                }
            }
        }
    }
}

/// Disposes everything `s` owns, children first; removes the scope itself when `remove`.
fn dispose_scope<W: Host>(w: &mut W, s: ScopeId, remove: bool) {
    let rt = w.rt();
    let Some(slot) = rt.scopes.get_mut(s.idx, s.ver) else {
        return;
    };
    let children = std::mem::take(&mut slot.children);
    let comps = std::mem::take(&mut slot.comps);
    let signals = std::mem::take(&mut slot.signals);
    let listeners = std::mem::take(&mut slot.listeners);
    let owned = std::mem::take(&mut slot.owned);
    for ch in children.into_iter().rev() {
        dispose_scope(w, ch, true);
    }
    for c in comps.into_iter().rev() {
        dispose_comp(w, c);
    }
    let rt = w.rt();
    for l in listeners {
        if let Some(ls) = rt.listeners.remove(l.idx, l.ver)
            && let Some(v) = rt.index.get_mut(&ls.name)
        {
            v.retain(|x| *x != l);
            if v.is_empty() {
                rt.index.remove(&ls.name);
            }
        }
    }
    for sig in signals {
        rt.signals.remove(sig.idx, sig.ver);
    }
    for o in owned.into_iter().rev() {
        match o {
            Owned::Node(n) => w.release_node(n),
            Owned::Cleanup(f) => f(w),
            Owned::CleanupFn(f, arg) => f(w, arg),
        }
    }
    if remove {
        let rt = w.rt();
        if let Some(slot) = rt.scopes.remove(s.idx, s.ver)
            && let Some(p) = slot.parent
            && let Some(ps) = rt.scopes.get_mut(p.idx, p.ver)
            && let Some(i) = ps.children.iter().position(|x| *x == s)
        {
            ps.children.swap_remove(i);
        }
    }
}

fn dispose_comp<W: Host>(w: &mut W, c: CompId) {
    let rt = w.rt();
    let Some(slot) = rt.comps.get_mut(c.idx, c.ver) else {
        return;
    };
    let owned = slot.owned.take();
    if let Some(o) = owned {
        dispose_scope(w, o, true);
    }
    let rt = w.rt();
    let Some(slot) = rt.comps.remove(c.idx, c.ver) else {
        return;
    };
    for d in slot.deps {
        if let Some(subs) = rt.subs_of_mut(d)
            && let Some(i) = subs.iter().position(|x| *x == c)
        {
            subs.swap_remove(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct W {
        rt: Rt<W>,
        log: Rc<RefCell<Vec<String>>>,
        released: Vec<u32>,
    }

    impl Host for W {
        fn rt(&mut self) -> &mut Rt<W> {
            &mut self.rt
        }
        fn rt_ref(&self) -> &Rt<W> {
            &self.rt
        }
        fn release_node(&mut self, n: u32) {
            self.released.push(n);
        }
    }

    fn world() -> W {
        W {
            rt: Rt::new(),
            log: Rc::default(),
            released: Vec::new(),
        }
    }

    #[test]
    fn effect_reruns_once_per_turn_when_any_input_changes() {
        let mut w = world();
        let a = w.signal(1);
        let b = w.signal(2);
        let log = w.log.clone();
        w.effect(move |w| {
            let s = w.get(a) + w.get(b);
            log.borrow_mut().push(format!("sum {s}"));
        });
        assert_eq!(*w.log.borrow(), vec!["sum 3"]);
        w.set(a, 10);
        w.set(b, 20);
        w.flush();
        assert_eq!(
            *w.log.borrow(),
            vec!["sum 3", "sum 30"],
            "two writes, one run"
        );
        w.set(a, 10);
        w.flush();
        assert_eq!(w.log.borrow().len(), 2, "an equal value changes nothing");
    }

    #[test]
    fn memo_cuts_off_unchanged_values() {
        let mut w = world();
        let a = w.signal(3);
        let parity = w.memo(move |w| w.get(a) % 2);
        let log = w.log.clone();
        w.effect(move |w| {
            let p = w.read(parity);
            log.borrow_mut().push(format!("p{p}"));
        });
        w.set(a, 5);
        w.flush();
        assert_eq!(
            *w.log.borrow(),
            vec!["p1"],
            "parity unchanged: the effect does not run"
        );
        w.set(a, 6);
        w.flush();
        assert_eq!(*w.log.borrow(), vec!["p1", "p0"]);
    }

    #[test]
    fn diamond_is_glitch_free() {
        let mut w = world();
        let a = w.signal(1);
        let b = w.memo(move |w| w.get(a) * 2);
        let c = w.memo(move |w| w.get(a) * 3);
        let log = w.log.clone();
        w.effect(move |w| {
            let (x, y) = (w.read(b), w.read(c));
            log.borrow_mut().push(format!("{x},{y}"));
        });
        w.set(a, 2);
        w.flush();
        assert_eq!(*w.log.borrow(), vec!["2,3", "4,6"], "never 4,3");
    }

    #[test]
    fn writes_during_propagation_land_in_the_next_turn() {
        let mut w = world();
        let a = w.signal(0);
        let b = w.signal(0);
        w.effect(move |w| {
            let v = w.get(a);
            w.set(b, v + 1);
        });
        let log = w.log.clone();
        w.effect(move |w| {
            let v = w.get(b);
            log.borrow_mut().push(format!("b{v}"));
        });
        assert_eq!(w.peek(b), Some(1));
        w.set(a, 5);
        w.flush();
        assert_eq!(w.peek(b), Some(6));
        assert_eq!(*w.log.borrow(), vec!["b1", "b6"]);
        assert_eq!(w.rt.stats.double_runs, 0);
    }

    #[test]
    fn disposing_a_scope_disposes_everything_it_owns() {
        let mut w = world();
        let src = w.signal(1);
        let (s, _) = w.scope(|w| {
            let x = w.signal(5);
            w.effect(move |w| {
                let _ = w.get(src) + w.get(x);
            });
            w.own_node(42);
            let log = w.log.clone();
            w.on_cleanup(move |_| log.borrow_mut().push("cleanup".into()));
            let name = w.rt().event_name("ping");
            w.listen(name, |_, _| {});
            w.scope(|w| w.signal(0u8));
        });
        assert_eq!(w.rt.readers(src.id).len(), 1);
        w.dispose(s);
        assert_eq!(
            w.rt.live(),
            LiveCounts {
                signals: 1,
                comps: 0,
                scopes: 1,
                listeners: 0
            }
        );
        assert_eq!(
            w.rt.readers(src.id).len(),
            0,
            "the effect no longer reads src"
        );
        assert_eq!(w.released, vec![42]);
        assert_eq!(*w.log.borrow(), vec!["cleanup"]);
    }

    #[test]
    fn an_effect_disposes_what_it_created_before_rerunning() {
        let mut w = world();
        let n = w.signal(2usize);
        w.effect(move |w| {
            let k = w.get(n);
            for _ in 0..k {
                w.signal(0u32);
            }
        });
        assert_eq!(w.rt.live().signals, 3);
        w.set(n, 5);
        w.flush();
        assert_eq!(w.rt.live().signals, 6, "the 2 old ones went; 5 new ones");
    }

    #[test]
    fn events_are_queued_and_scoped_by_boundaries() {
        let mut w = world();
        let ping = w.rt().event_name("ping");
        let root = w.rt.root();
        let item_a = w.new_scope_in(root);
        let item_b = w.new_scope_in(root);
        w.set_boundary(item_b, Some(Boundary::Names(smallvec::smallvec![ping])));
        let log = w.log.clone();
        w.within(item_a, |w| {
            w.listen(ping, move |_, m| {
                log.borrow_mut().push(format!(
                    "a hears {}",
                    m.payload.downcast_ref::<i32>().unwrap()
                ))
            });
        });
        let log = w.log.clone();
        let inner_b = w.new_scope_in(item_b);
        w.within(inner_b, |w| {
            w.listen(ping, move |_, _| log.borrow_mut().push("b hears".into()));
        });
        w.emit(item_a, ping, Rc::new(1));
        assert!(w.log.borrow().is_empty(), "queued, not delivered at once");
        w.flush();
        assert_eq!(*w.log.borrow(), vec!["a hears 1"]);
        w.emit(inner_b, ping, Rc::new(2));
        w.flush();
        assert_eq!(*w.log.borrow(), vec!["a hears 1", "b hears"]);
    }

    #[test]
    fn local_events_follow_the_live_boundary_and_never_fall_back_to_a_broadcast() {
        let mut w = world();
        let ping = w.rt().event_name("ping");
        let root = w.rt.root();
        let group = w.new_scope_in(root);
        let from = w.new_scope_in(root);
        let to = w.new_scope_in(root);
        w.rt.mark_item(from, 1);
        w.rt.mark_item(to, 2);
        w.listen(ping, |w, _| w.log.borrow_mut().push("outside".into()));
        w.within(to, |w| {
            w.listen(ping, |w, _| w.log.borrow_mut().push("detail".into()));
        });
        w.set_boundary(group, Some(Boundary::Names(smallvec::smallvec![ping])));
        w.emit_to(from, ping, Rc::new(()), Some(2));
        w.set_event_parent(from, Some(group));
        w.flush();
        assert!(w.log.borrow().is_empty());
        w.set_event_parent(to, Some(group));
        w.emit_to(from, ping, Rc::new(()), Some(2));
        w.flush();
        assert_eq!(*w.log.borrow(), vec!["detail"]);
        w.dispose(to);
        w.set_event_parent(from, None);
        w.emit_to(from, ping, Rc::new(()), Some(2));
        w.flush();
        assert_eq!(*w.log.borrow(), vec!["detail"]);
    }

    #[test]
    fn event_chains_are_cut_after_sixteen_hops() {
        let mut w = world();
        let ping = w.rt().event_name("ping");
        let root = w.rt.root();
        let count = Rc::new(RefCell::new(0));
        let c = count.clone();
        w.listen(ping, move |w, _| {
            *c.borrow_mut() += 1;
            w.emit(root, ping, Rc::new(()));
        });
        w.emit(root, ping, Rc::new(()));
        w.flush();
        assert_eq!(*count.borrow(), MAX_HOPS as i32);
        assert_eq!(w.rt.stats.events_dropped, 1);
    }

    #[test]
    fn event_fan_out_is_bounded() {
        let mut w = world();
        let ping = w.rt().event_name("ping");
        let root = w.rt.root();
        let count = Rc::new(RefCell::new(0u32));
        for _ in 0..4 {
            let c = count.clone();
            w.listen(ping, move |w, _| {
                *c.borrow_mut() += 1;
                w.emit(root, ping, Rc::new(()));
            });
        }
        w.emit(root, ping, Rc::new(()));
        w.flush();
        assert!(
            *count.borrow() <= 4 * MAX_EVENTS_PER_FLUSH,
            "{}",
            count.borrow()
        );
        assert!(w.rt.stats.events_dropped > 0);
        assert!(!w.rt.pending());
    }

    #[test]
    fn bindings_run_without_closures() {
        fn bump(w: &mut W, a: [u32; 4]) {
            let s: Signal<u32> = Signal {
                id: SignalId {
                    idx: a[0],
                    ver: a[1],
                },
                _t: PhantomData,
            };
            let v = w.get(s);
            w.log.borrow_mut().push(format!("bind {v} {}", a[2]));
        }
        let mut w = world();
        let s = w.signal(7u32);
        w.bind(bump, [s.id.idx, s.id.ver, 99, 0]);
        w.set(s, 8);
        w.flush();
        assert_eq!(*w.log.borrow(), vec!["bind 7 99", "bind 8 99"]);
    }
}
