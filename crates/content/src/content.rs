//! The Content thread (`02a` §1.2 "Content loop", `05e` §1, `04c` C12).
//!
//! Content sleeps until something arrives, then runs one turn, always in this order: every
//! waiting input through the next button press; dependents of changes; the backend (bounded, and it
//! stops as soon as input arrives); dependents again; layout of what is marked, for items being
//! shown; encoding of the changed chunks into GPU-mapped memory; one transaction, applied whole by
//! the Stage. Then, while no input waits, one unit of deferred work at a time (building an item
//! that is about to be shown), at most 0.5 ms each.

use crate::bus::Envelope;
use crate::encode::{Encoder, publish};
use crate::reactive::RtExt;
use crate::rows::{Action, NIL, NodeIdx};
use crate::store::Store;
use crate::style::{Styles, TextStyle};
use crate::text::TextSys;
use crate::text::field::{Edit, Source};
use crate::text::keys::keysym;
use crate::world::World;
use lince_wire::time::{real_ns, timer_ns};
use lince_wire::dynamics::{
    AreaId, Conflict, DynContentEvent, PauseReason, QuantityOp, RecordKey, WorldId,
};
use lince_wire::{
    AccessAction, ContentEnds, ContentGrants, DynCmd, FontDb, FreeMsg, ImeEvent, ImeState,
    InputSeq, ItemId, Lod, Mods, PointerKind, ShellRequest, Txn, UiEvent, now_ns,
};
use std::collections::VecDeque;
use std::sync::Arc;

/// Longest deferred unit (`02a` §1.2 step 8).
pub const UNIT_NS: u64 = 500_000;
/// Deferred units gathered into one transaction, at most (`02a` §1.2 step 8).
pub const UNITS_PER_TXN_NS: u64 = 4_000_000;
/// How long Live demand lasts before the item is built (see [`Sched::promote_dwell_ns`]).
pub const PROMOTE_DWELL_NS: u64 = 100_000_000;
/// Budget for backend messages per turn (`02a` §1.2 step 3).
pub const BUS_BUDGET_NS: u64 = 2_000_000;
/// Live demand that ended this long ago releases the presentation (`02b` §4.2).
pub const RELEASE_GRACE_NS: u64 = 2_000_000_000;
/// MIME type of native text selections.
pub const TEXT_MIME: &str = "text/plain;charset=utf-8";

/// One Content turn, for the measurement records (`02f` Part 17).
#[cfg(feature = "measure")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TurnRec {
    pub turn: u64,
    pub covers_input: InputSeq,
    pub events: u32,
    pub t_begin: u64,
    pub t_handlers: u64,
    pub t_flush: u64,
    pub t_layout: u64,
    pub t_publish: u64,
    pub runs: u64,
    pub chunks: u32,
}

/// How Content schedules the builds of items the views asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sched {
    /// The newest demands first (in the Stage's order); otherwise first come, first built.
    pub newest_first: bool,
    /// Deferred units gathered into one transaction, at most this long; 0: one per unit.
    pub units_per_txn_ns: u64,
    /// An item is built once its Live demand has lasted this long: a card that only sweeps
    /// through the view (a layout in motion, a fast pan) is never built (0: at once).
    pub promote_dwell_ns: u64,
}

impl Default for Sched {
    fn default() -> Self {
        Sched {
            newest_first: true,
            units_per_txn_ns: UNITS_PER_TXN_NS,
            promote_dwell_ns: PROMOTE_DWELL_NS,
        }
    }
}

/// What an Area of Influence is doing, as Content shows it.
#[derive(Clone, Debug, PartialEq)]
pub enum AreaStatus {
    /// Its rules apply.
    Active,
    /// A write was refused or conflicted: the Area stops until resumed (R22).
    Suspended(Conflict),
    Paused(PauseReason),
}

/// The Content thread's state.
pub struct Content {
    pub w: World,
    pub turn: u64,
    covers_input: InputSeq,
    published_input: InputSeq,
    /// Clicks of assistive technology run this turn (`Txn::access`, stage DS-47): filled only
    /// here, from the accessibility bridge's requests, never through `World`.
    access_clicks: Vec<(ItemId, lince_wire::NodeRef)>,
    /// `Tab` passed an item's last (first) control this turn (`Txn::tab_out`): the Stage moves the
    /// keyboard to the next element in reading order (stage DS-58; the shell's one-off).
    tab_out: Option<lince_wire::TabOut>,
    #[allow(
        clippy::vec_box,
        reason = "transactions travel through the rings as boxes; the boxes are what is recycled"
    )]
    txn_pool: Vec<Box<Txn>>,
    /// Items waiting to be built, nearest first (the Stage's demand order).
    pub deferred: VecDeque<ItemId>,
    /// The items in `deferred`, so a burst of a thousand demands does not search the queue
    /// a thousand times.
    queued: rustc_hash::FxHashSet<ItemId>,
    /// Backend messages not yet applied (the Program fills it from the Bus).
    pub bus: VecDeque<Envelope>,
    /// Presses dropped by the binding-generation rule: their releases are dropped too (C12.3).
    dropped_press: Vec<(ItemId, u32)>,
    /// The newest turns' records (at most 8,192; older ones are dropped in halves).
    #[cfg(feature = "measure")]
    pub records: Vec<TurnRec>,
    /// Over the whole run: turns, Content's busy time in them, transactions published.
    #[cfg(feature = "measure")]
    pub turns_total: u64,
    #[cfg(feature = "measure")]
    pub busy_ns: u64,
    #[cfg(feature = "measure")]
    pub txns_total: u64,
    /// Where the next Live demand of this turn goes in the deferred queue: the newest demands
    /// are built first, in the order the Stage sent them (nearest the view's centre first).
    front: usize,
    /// How builds are scheduled (kept switchable to measure against the plain queue).
    pub sched: Sched,
    /// Items whose Live demand ended and whose release grace runs: only these are looked at
    /// each turn (a turn costs what changed, not the number of items).
    releasing: rustc_hash::FxHashSet<ItemId>,
    pub access: Option<crate::access::Access>,
    /// Area writes waiting for their receipt: mutation → (world, Record).
    dyn_pending: rustc_hash::FxHashMap<crate::bus::MutationId, (WorldId, RecordKey)>,
    pub areas: rustc_hash::FxHashMap<AreaId, AreaStatus>,
    stop: bool,
    /// Component code ran since the last turn (a handler, a backend message, a worker's result, a
    /// build): the turn-end hooks run ([`World::on_turn_end`]).
    ran: bool,
}

/// The default text style of Content's own UI.
pub fn default_text() -> TextStyle {
    TextStyle {
        face: 0,
        size: 14.0,
        line_height: 1.3,
        colour: crate::theme::colour(crate::theme::slot::INK),
    }
}

impl Content {
    /// Content over the grants the Stage made and the font database shared with it.
    pub fn new(grants: ContentGrants, fonts: Arc<FontDb>) -> Result<Content, String> {
        let ContentGrants {
            block_index,
            block,
            styles,
            font_insts,
            glyph_info,
        } = grants;
        let text = TextSys::new(fonts, font_insts, glyph_info)?;
        let styles = Styles::new(styles, default_text());
        let enc = Encoder::new(block_index, block);
        Ok(Content::from_world(World::new(text, styles, enc)))
    }

    pub fn from_world(w: World) -> Content {
        Content {
            w,
            turn: 0,
            covers_input: 0,
            published_input: 0,
            access_clicks: Vec::new(),
            tab_out: None,
            txn_pool: Vec::new(),
            deferred: VecDeque::new(),
            queued: Default::default(),
            bus: VecDeque::new(),
            dropped_press: Vec::new(),
            #[cfg(feature = "measure")]
            records: Vec::new(),
            #[cfg(feature = "measure")]
            turns_total: 0,
            #[cfg(feature = "measure")]
            busy_ns: 0,
            #[cfg(feature = "measure")]
            txns_total: 0,
            front: 0,
            sched: Sched::default(),
            releasing: Default::default(),
            access: None,
            dyn_pending: Default::default(),
            areas: Default::default(),
            stop: false,
            ran: false,
        }
    }

    pub fn stopped(&self) -> bool {
        self.stop
    }

    /// Something the Stage gave back (G5).
    pub fn free(&mut self, msg: FreeMsg) {
        match msg {
            FreeMsg::Chunk {
                range,
                glyph_uses: _,
            } => {
                self.w.styles.gpu_range_freed(range);
                self.w.enc.alloc.free(range);
            }
            FreeMsg::Inner(s) => self.w.enc.free_inner(s),
            FreeMsg::Clip(s) => self.w.enc.free_clip(s),
            FreeMsg::Surface(s) => self.w.images.free_slot(s),
            FreeMsg::Txn(mut t) if self.txn_pool.len() < 8 => {
                t.clear();
                self.txn_pool.push(t);
            }
            _ => {}
        }
    }

    /// Opens a step if none is open (C-123): the input of a turn and the turn are one step, and
    /// list rows are built in it only while it stays within [`crate::list::STEP_NS`].
    fn open_step(&mut self) {
        if self.w.step_started == 0 {
            self.w.step_started = now_ns();
            self.w.step_rows = 0;
            self.w.step_build_ns = 0;
        }
    }

    /// Handles one event from the Stage. After an input event, what its handler changed runs its
    /// dependents before the next event is handled, so a key sees what the key before it made —
    /// the editor an Enter opened, the draft a typed character updated (C-129; Life's LF-23 found
    /// both with keys sent at once).
    pub fn handle(&mut self, ev: UiEvent) {
        let input = matches!(
            ev,
            UiEvent::Key { .. }
                | UiEvent::Ime { .. }
                | UiEvent::Pointer { .. }
                | UiEvent::Paste { .. }
                | UiEvent::Access { .. }
        );
        let previous = self.w.store.input_item;
        self.w.store.input_item = match &ev {
            UiEvent::Key { item, .. } | UiEvent::Ime { item, .. } | UiEvent::Paste { item, .. } => {
                self.w.focus.map(|(focused, _)| focused).or(Some(*item))
            }
            UiEvent::Pointer { item, .. } | UiEvent::Access { item, .. } => Some(*item),
            _ => None,
        };
        self.handle_event(ev);
        if input {
            self.w.flush();
        }
        self.w.store.input_item = previous;
    }

    fn handle_event(&mut self, ev: UiEvent) {
        self.open_step();
        if !matches!(
            ev,
            UiEvent::Configure { .. }
                | UiEvent::Demand { .. }
                | UiEvent::Block { .. }
                | UiEvent::ImageFailed { .. }
                | UiEvent::Frame { .. }
                | UiEvent::Presented { .. }
                | UiEvent::ItemBlock { .. }
                | UiEvent::Stop
        ) {
            self.ran = true;
        }
        let w = &mut self.w;
        match ev {
            UiEvent::Configure {
                item,
                size_serial,
                size,
                px_per_logical,
            } => {
                let mut resized = None;
                if let Some(it) = w.items.get_mut(&item) {
                    if it.size != size || it.px_per_logical != px_per_logical {
                        if it.px_per_logical != px_per_logical {
                            w.images.ask = true;
                        }
                        it.size = size;
                        it.px_per_logical = px_per_logical;
                        if it.root != NIL {
                            w.rows.mark(it.root, crate::rows::dirty::MEASURE);
                        }
                        resized = it.size_sig;
                        w.layout_dirty.insert(item);
                        if it.summary.is_some() {
                            it.summary_dirty = true;
                        }
                        if w.images.summaries.contains_key(&item) {
                            w.images.ask = true;
                        }
                    }
                    it.size_serial = size_serial;
                    it.serial_dirty = true;
                    w.items_dirty.insert(item);
                } else {
                    w.early.entry(item).or_default().config =
                        Some((size_serial, size, px_per_logical));
                }
                if let Some(s) = resized {
                    w.notify(s);
                }
            }
            UiEvent::Demand {
                item,
                level,
                scale,
                moving,
            } => {
                let demand_signal = w
                    .items
                    .get(&item)
                    .filter(|it| it.scale != scale || it.demand != level)
                    .and_then(|it| it.demand_sig);
                let now = w.now_ns;
                if let Some(it) = w.items.get_mut(&item) {
                    if it.scale != scale
                        || (it.demand != level && w.images.summaries.contains_key(&item))
                    {
                        w.images.ask = true;
                    }
                    it.scale = scale;
                    if level == Lod::Live && it.demand != Lod::Live {
                        // Camera motion and the delay before painting a newly
                        // visible control belong to the display clock. A frozen
                        // simulation must not strand a view at Summary.
                        it.live_at = if moving && !w.immediate.contains(&item) {
                            Some(real_ns())
                        } else {
                            None
                        };
                    } else if level != Lod::Live {
                        it.live_at = None;
                    }
                    it.demand = level;
                    if level == Lod::Live {
                        it.release_at = None;
                        if !it.is_live() && self.queued.insert(item) {
                            if self.sched.newest_first {
                                let at = self.front.min(self.deferred.len());
                                self.deferred.insert(at, item);
                                self.front = at + 1;
                            } else {
                                self.deferred.push_back(item);
                            }
                        }
                    } else if it.is_live() && it.release_at.is_none() {
                        it.release_at = Some(now + RELEASE_GRACE_NS);
                        self.releasing.insert(item);
                    }
                    if level >= Lod::Summary && it.summary.is_none() {
                        it.summary_dirty = true;
                        w.items_dirty.insert(item);
                    }
                } else {
                    w.early.entry(item).or_default().demand = Some(level);
                }
                if let Some(sig) = demand_signal {
                    w.notify(sig);
                }
                if level == Lod::Live && !w.terms.is_empty() {
                    w.term_shown(item);
                }
            }
            UiEvent::Key {
                seq,
                item,
                keysym,
                pressed,
                repeat,
                mods,
                text,
                ..
            } => {
                self.covers_input = self.covers_input.max(seq);
                if pressed {
                    self.key(seq, item, keysym, mods, text.as_deref(), repeat);
                } else if let Some((owner, node)) = self.w.focus
                    && owner == item
                    && self.w.accepts_input(node)
                    && let Some(release) = self
                        .w
                        .rows
                        .handlers
                        .get(&node)
                        .and_then(|h| h.key_release.clone())
                {
                    self.w.input_seq = seq;
                    release(&mut self.w, node, keysym);
                }
            }
            UiEvent::Ime { seq, item, ev, .. } => {
                self.covers_input = self.covers_input.max(seq);
                self.ime(item, &ev);
            }
            UiEvent::Pointer {
                seq,
                item,
                node,
                bind_gen,
                kind,
                local,
                mods,
                ..
            } => {
                self.covers_input = self.covers_input.max(seq);
                self.w.input_seq = seq;
                self.pointer(item, node.0, bind_gen, kind, local, mods);
            }
            UiEvent::Paste {
                seq,
                item: _,
                mime,
                data,
            } => {
                self.covers_input = self.covers_input.max(seq);
                match self.w.pasted(seq, &mime, data.clone()) {
                    Some(Some((n, text))) => {
                        if self.w.fields.contains_key(&n) {
                            self.edit_field(
                                n,
                                |f, sys| f.insert_text(sys, &text, Source::Paste),
                                seq,
                            );
                        }
                        return;
                    }
                    Some(None) => return,
                    None => {}
                }
                let text = String::from_utf8_lossy(&data).into_owned();
                if let Some((_, n)) = self.w.focus
                    && self.w.accepts_input(n)
                {
                    if self.w.fields.contains_key(&n) {
                        self.edit_field(n, |f, sys| f.insert_text(sys, &text, Source::Paste), seq);
                    } else if let Some(h) =
                        self.w.rows.handlers.get(&n).and_then(|h| h.text.clone())
                    {
                        h(&mut self.w, n, &text);
                    }
                }
            }
            UiEvent::SelectionRequest { id, mime } => {
                if let Some((offered, data)) = self.w.binary_selections.get(&id)
                    && **offered == *mime
                {
                    self.w.shell.push(ShellRequest::SelectionData {
                        id,
                        mime,
                        data: data.clone(),
                    });
                } else if let Some(t) = self.w.selections.get(&id).cloned() {
                    let data: Arc<[u8]> = Arc::from(t.as_bytes());
                    self.w
                        .shell
                        .push(ShellRequest::SelectionData { id, mime, data });
                }
            }
            UiEvent::Access { item, node, action } => self.access_action(item, node.0, action),
            UiEvent::Scroll { item, slot, offset } => {
                let list = self
                    .w
                    .lists
                    .iter()
                    .find(|(n, _)| self.w.rows.inner[**n as usize] == slot)
                    .map(|(n, _)| *n);
                let grouped = if self.w.scroll_groups.is_empty() {
                    None
                } else {
                    self.w.scroll_groups.member_with_slot(&self.w.rows, slot)
                };
                if let Some(n) = grouped {
                    self.w.scroll_group_heard(n, offset);
                } else if let Some(l) = list {
                    crate::list::on_scroll(&mut self.w, l, offset[1]);
                } else {
                    self.w.scroll_offsets.insert(slot, offset[1]);
                    if !self.w.terms.is_empty() {
                        self.w.term_scrolled(slot, offset[1]);
                    }
                }
                if !self.w.area_fields.is_empty() {
                    self.w.area_scrolled(item);
                }
            }
            UiEvent::Focus { item, gained, .. } => {
                if gained {
                    self.w.stage_focus = Some(item);
                } else {
                    if self.w.pressed.is_some_and(|(source, _)| source == item) {
                        self.w.cancel_press();
                    }
                    if self.w.stage_focus == Some(item) {
                        self.w.stage_focus = None;
                    }
                    if self.w.focus.is_some_and(|f| f.0 == item) {
                        self.w.set_focus(None);
                    }
                }
            }
            UiEvent::KeyboardHeld { on } => self.w.set_keyboard_held(on),
            UiEvent::Command { seq, item, command } => {
                self.covers_input = self.covers_input.max(seq);
                self.w.command(command, item, seq);
            }
            UiEvent::Mode { edit } => self.w.shell_event(&crate::world::ShellEvent::Mode { edit }),
            UiEvent::PopupDismissed { popup } => self
                .w
                .shell_event(&crate::world::ShellEvent::PopupDismissed { popup }),
            UiEvent::Tooltip {
                item,
                node,
                bind_gen,
                on,
                by_keyboard,
            } => {
                let n = node.0;
                let live = self.w.rows.is_live(n)
                    && self.w.rows.ver[n as usize] == bind_gen
                    && self.w.rows.item[n as usize] == item;
                let (text, anchored) = match self.w.rows.handlers.get(&n).filter(|_| live) {
                    Some(h) => (h.tooltip.clone(), h.tooltip_anchored),
                    None => (None, false),
                };
                self.w.shell_event(&crate::world::ShellEvent::Tooltip {
                    item,
                    node: n,
                    bind_gen,
                    on,
                    by_keyboard,
                    text,
                    anchored,
                });
            }
            UiEvent::Hover {
                item,
                node,
                bind_gen,
                on,
            } => {
                let n = node.0;
                let live = self.w.rows.is_live(n)
                    && self.w.rows.ver[n as usize] == bind_gen
                    && self.w.rows.item[n as usize] == item;
                if live && let Some(h) = self.w.rows.handlers.get(&n).and_then(|h| h.hover.clone())
                {
                    self.ran = true;
                    h(&mut self.w, n, on);
                }
            }
            UiEvent::Value {
                item,
                node,
                bind_gen,
                fraction,
                phase,
            } => {
                self.covers_input = self.covers_input.max(self.w.input_seq);
                let n = node.0;
                let live = self.w.rows.is_live(n)
                    && self.w.rows.ver[n as usize] == bind_gen
                    && self.w.rows.item[n as usize] == item;
                if live
                    && self.w.accepts_input(n)
                    && let Some((_, h)) = self.w.rows.handlers.get(&n).and_then(|h| h.value.clone())
                {
                    self.w.native_event(n, crate::NativeEvent::Value(fraction, phase));
                    h(&mut self.w, n, fraction, phase);
                }
            }
            UiEvent::DeleteRequest { items, windows } => self
                .w
                .shell_event(&crate::world::ShellEvent::DeleteRequest { items, windows }),
            UiEvent::MountedWindow { window, workspace } => {
                let previous = match workspace {
                    Some(ws) => self.w.mounted_windows.insert(window, ws),
                    None => self.w.mounted_windows.remove(&window),
                };
                if previous.is_some() && previous != workspace {
                    self.w
                        .shell_event(&crate::world::ShellEvent::WindowUnmounted { window });
                }
            }
            UiEvent::Selection { items, windows } => self
                .w
                .shell_event(&crate::world::ShellEvent::Selection { items, windows }),
            UiEvent::CommandRefused { command, reason } => {
                self.w
                    .shell_event(&crate::world::ShellEvent::CommandRefused {
                        command,
                        reason: Arc::from(reason),
                    })
            }
            UiEvent::ItemBlock { first, count } => self.w.grant_items(first, count),
            UiEvent::CanvasZoom {
                workspace, zoom, ..
            } => self
                .w
                .shell_event(&crate::world::ShellEvent::CanvasZoom { workspace, zoom }),
            UiEvent::WorkspaceShown { output, workspace } => self
                .w
                .shell_event(&crate::world::ShellEvent::WorkspaceShown { output, workspace }),
            UiEvent::FocusEnter { item, from_end } => {
                let order = self.w.focus_order(item);
                if let Some(&n) = if from_end {
                    order.last()
                } else {
                    order.first()
                } {
                    let was = std::mem::replace(&mut self.w.in_key, true);
                    self.w.set_focus(Some(n));
                    self.w.in_key = was;
                }
            }
            UiEvent::Spawned {
                owner,
                batch,
                items,
            } => self.w.spawned(owner, batch, items),
            UiEvent::Area { item, change } => self
                .w
                .shell_event(&crate::world::ShellEvent::AreaCrossing { item, change }),
            UiEvent::AreaMembership { item, change } => self
                .w
                .shell_event(&crate::world::ShellEvent::AreaMembership { item, change }),
            UiEvent::CardPlaneGone { item, area } => self.w.card_plane_gone(item, area),
            UiEvent::AreaOf {
                item,
                key,
                world,
                area,
            } => self.w.area_of(item, key, world, area),
            UiEvent::Block { index, grant } => crate::encode::grant_block(&mut self.w, index, grant),
            UiEvent::ImageFailed { slot } => self.w.image_failed(slot),
            UiEvent::TextureFailed { id, why } => {
                self.w
                    .shell_event(&crate::world::ShellEvent::TextureFailed {
                        id: Arc::from(id),
                        why: Arc::from(why),
                    })
            }
            UiEvent::Frame {
                item,
                time,
                interval,
                ..
            } => {
                self.w.term_frame(item);
                self.w.shell_event(&crate::world::ShellEvent::Frame {
                    item,
                    time,
                    interval,
                });
            }
            UiEvent::Presented { item, stamp, time } => {
                self.w.shell_event(&crate::world::ShellEvent::Presented { item, stamp, time });
            }
            UiEvent::FileGranted { item, grants } => self.w.file_granted(item, grants),
            UiEvent::FileRefused { item, reason } => self.w.file_refused(item, reason),
            UiEvent::DragOutEnded { item, dropped } => self.w.drag_out_ended(item, dropped),
            UiEvent::DragOutFinished { item, action } => self.w.drag_out_finished(item, action),
            UiEvent::PreviewDrag { item, over, at } => self.w.preview_drag_over(item, over, at),
            UiEvent::PreviewDragEnded { item, carry, moved } => {
                self.w.preview_drag_ended(item, carry, moved)
            }
            UiEvent::EffectChecked {
                effect,
                revision,
                diagnostics,
            } => self
                .w
                .shell_event(&crate::world::ShellEvent::EffectChecked {
                    effect,
                    revision,
                    diagnostics,
                }),
            UiEvent::TileGroup {
                workspace,
                group,
                members,
                active,
            } => self.w.shell_event(&crate::world::ShellEvent::TileGroup {
                workspace,
                group,
                members,
                active,
            }),
            UiEvent::Switcher(ev) => self.w.shell_event(&crate::world::ShellEvent::Switcher(ev)),
            UiEvent::Scratch { items } => self
                .w
                .shell_event(&crate::world::ShellEvent::Scratch { items }),
            UiEvent::Subject {
                item,
                flags,
                grouped,
                one_group,
            } => self.w.shell_event(&crate::world::ShellEvent::Subject {
                item,
                flags,
                grouped,
                one_group,
            }),
            UiEvent::Stop => self.stop = true,
            _ => {}
        }
    }

    /// An event from Dynamics. An Area's write is an ordinary Record edit through the store
    /// (shown at once, sent to the backend, confirmed by receipt); its receipt goes back to
    /// Dynamics, so a refused write suspends the Area (R22).
    pub fn dynamics(&mut self, ev: DynContentEvent) {
        self.ran = true;
        match ev {
            DynContentEvent::Write { world, change, .. } => {
                self.write_crossing(world, change, None);
            }
            DynContentEvent::PlanarWrite {
                world,
                press,
                change,
            } => {
                let Some((board, permit)) = self.w.begin_planar_write(world, press, change.record)
                else {
                    self.w.dyn_out.push(DynCmd::Receipt {
                        world,
                        record: change.record,
                        accepted: true,
                    });
                    return;
                };
                if let Some(id) = self.write_crossing(world, change, Some(permit)) {
                    self.w.on_receipt(id, move |w, result| {
                        if result.is_ok() && w.items.contains_key(&board) {
                            w.report_operation(board, "move a task");
                        }
                    });
                }
            }
            DynContentEvent::Suspended {
                areas, conflict, ..
            } => {
                for a in areas.iter() {
                    self.areas
                        .insert(*a, AreaStatus::Suspended(conflict.clone()));
                    self.w
                        .set_area_status(*a, AreaStatus::Suspended(conflict.clone()));
                }
            }
            DynContentEvent::Paused { area, reason, .. } => {
                self.areas.insert(area, AreaStatus::Paused(reason));
                self.w.set_area_status(area, AreaStatus::Paused(reason));
            }
            DynContentEvent::Influence { query, lines, .. } => {
                self.w.influence_answer(query, lines)
            }
            _ => {}
        }
    }

    fn write_crossing(
        &mut self,
        world: WorldId,
        change: lince_wire::Change,
        permit: Option<crate::place::PlanarPermit>,
    ) -> Option<crate::bus::MutationId> {
        let record = change.record;
        let Some(qf) = self.w.schema.id("quantity") else {
            self.w.dyn_out.push(DynCmd::Receipt {
                world,
                record,
                accepted: false,
            });
            return None;
        };
        let guard = permit.map(|permit| crate::bus::PlanarTransition {
            permit,
            quantity: self.w.store.confirmed(record, qf),
            operation: change.quantity,
        });
        let quantity = change.quantity.map(|op| {
            let cur = self.w.store.peek(record, qf);
            let cur = match cur {
                crate::bus::Value::Int(i) => i as f64,
                crate::bus::Value::Float(f) => f,
                _ => 0.0,
            };
            let dec = |d: &lince_wire::dynamics::Decimal| {
                d.mantissa() as f64 / 10f64.powi(d.scale() as i32)
            };
            let v = match &op {
                QuantityOp::Set(d) => dec(d),
                QuantityOp::Add(d) => cur + dec(d),
                QuantityOp::Sub(d) => cur - dec(d),
                QuantityOp::Mul(d) => cur * dec(d),
                QuantityOp::Div(d) => {
                    if dec(d) != 0.0 {
                        cur / dec(d)
                    } else {
                        cur
                    }
                }
            };
            let value = if v.fract() == 0.0 && v.abs() < 9.0e15 {
                crate::bus::Value::Int(v as i64)
            } else {
                crate::bus::Value::Float(v)
            };
            (qf, value)
        });
        let id = self.w.area_change(
            record,
            quantity,
            change.assert.into(),
            change.retract.into(),
            change.assign.into(),
            change.unassign.into(),
            guard,
        );
        self.dyn_pending.insert(id, (world, record));
        Some(id)
    }

    /// Resumes a suspended or paused Area ([`World::resume_area`]).
    pub fn resume_area(&mut self, area: AreaId) {
        self.areas.insert(area, AreaStatus::Active);
        self.w.resume_area(area);
    }

    /// Receipts of Area writes go back to Dynamics.
    fn dyn_receipts(&mut self) {
        for (id, accepted) in self.w.store.receipts.drain(..) {
            if let Some((world, record)) = self.dyn_pending.remove(&id) {
                self.w.dyn_out.push(DynCmd::Receipt {
                    world,
                    record,
                    accepted,
                });
            }
        }
    }

    fn run_action(&mut self, a: &Action, n: NodeIdx) {
        if !self.w.accepts_input(n) {
            return;
        }
        if self.w.rows.handlers.get(&n).is_some_and(|h| h.click.is_some()) {
            self.w.native_event(n, crate::NativeEvent::Activated);
        }
        self.w.perform_action(a, n);
    }

    /// A key, delivered to Content's own focus inside native content (C12.2).
    fn key(
        &mut self,
        seq: InputSeq,
        item: ItemId,
        ks: u32,
        mods: Mods,
        text: Option<&str>,
        repeat: bool,
    ) {
        self.w.in_key = true;
        self.w.input_seq = seq;
        self.key_inner(seq, item, ks, mods, text, repeat);
        self.w.in_key = false;
    }

    fn key_inner(
        &mut self,
        seq: InputSeq,
        item: ItemId,
        ks: u32,
        mods: Mods,
        text: Option<&str>,
        repeat: bool,
    ) {
        if let Some((_, n)) = self.w.focus
            && !self.w.accepts_input(n)
        {
            if matches!(ks, keysym::TAB | keysym::ISO_LEFT_TAB) && self.w.rows.is_live(n) {
                return self.focus_next(
                    n,
                    ks == keysym::ISO_LEFT_TAB || mods.has(Mods::SHIFT),
                    seq,
                );
            }
            self.w.set_focus(None);
            if ks != keysym::ESCAPE {
                return;
            }
        }
        let focus = self.w.focus.map(|f| f.1);
        // Menu or Shift+F10 opens the same actions as a secondary click.
        let chord = mods.0 & (Mods::SHIFT | Mods::CTRL | Mods::ALT | Mods::SUPER);
        if !repeat
            && ((ks == 0xff67 && chord == 0) || (ks == 0xffc7 && chord == Mods::SHIFT))
            && let Some(n) = focus
            && self.context_menu(n, None)
        {
            return;
        }
        if let Some(n) = focus
            && let Some(h) = self
                .w
                .rows
                .handlers
                .get(&n)
                .and_then(|h| h.key_mods.clone())
            && h(&mut self.w, n, ks, mods, repeat)
        {
            return;
        }
        if let Some(n) = focus
            && let Some(h) = self.w.rows.handlers.get(&n).and_then(|h| h.key.clone())
            && h(&mut self.w, n, ks, repeat)
        {
            return;
        }
        if let Some(n) = focus
            && let Some(t) = text
            && !t.is_empty()
            && !mods.has(Mods::CTRL)
            && !t.chars().any(char::is_control)
            && let Some(h) = self.w.rows.handlers.get(&n).and_then(|h| h.text.clone())
            && h(&mut self.w, n, t)
        {
            return;
        }
        let Some(n) = focus else {
            if self.root_key(item, NIL, ks, mods, repeat) {
                return;
            }
            if ks == keysym::TAB || ks == keysym::ISO_LEFT_TAB {
                let order = self.w.focus_order(item);
                let back = ks == keysym::ISO_LEFT_TAB || mods.has(Mods::SHIFT);
                self.w.set_focus(if back { order.last() } else { order.first() }.copied());
                return;
            }
            self.forward_undo(ks, mods);
            return;
        };
        if let Some(fs) = self.w.fields.get(&n) {
            if ks == keysym::RETURN && !fs.field.multiline && (repeat || fs.field.is_composing()) {
                return;
            }
            self.edit_field(n, |f, sys| f.key(sys, ks, mods, text), seq);
            return;
        }
        match ks {
            keysym::TAB => return self.focus_next(n, mods.has(Mods::SHIFT), seq),
            keysym::ISO_LEFT_TAB => return self.focus_next(n, true, seq),
            keysym::RETURN | keysym::SPACE if !repeat => {
                if let Some(a) = self.w.rows.handlers.get(&n).and_then(|h| h.click.clone()) {
                    return self.run_action(&a, n);
                }
            }
            _ => {}
        }
        if self.root_key(self.w.rows.item[n as usize], n, ks, mods, repeat) {
            return;
        }
        if ks == keysym::ESCAPE {
            self.w.set_focus(None);
            return;
        }
        self.forward_undo(ks, mods);
    }

    /// An undo chord no element used (a text field undoes its own text and keeps it) is the
    /// Stage's command (stage DS-84, shell's one-off): `Ctrl+Z` undoes the scene's newest change,
    /// `Ctrl+Shift+Z` and `Ctrl+Y` redo.
    fn forward_undo(&mut self, ks: u32, mods: Mods) {
        if !mods.has(Mods::CTRL) || mods.has(Mods::ALT) || mods.has(Mods::SUPER) {
            return;
        }
        let shift = mods.has(Mods::SHIFT);
        let command = match ks {
            keysym::LOWER_Z | 0x5a if shift => lince_wire::screen::command::REDO,
            keysym::LOWER_Z | 0x5a => lince_wire::screen::command::UNDO,
            keysym::LOWER_Y | 0x59 if !shift => lince_wire::screen::command::REDO,
            _ => return,
        };
        self.w.stage_command(command);
    }

    /// The key handlers of `item`'s root, for a key nothing focused used (`focused`: the control
    /// that left it, `NIL` when nothing in the item has focus; the root's handlers did not run
    /// already as the focused control's). Whether the key was used.
    fn root_key(
        &mut self,
        item: ItemId,
        focused: NodeIdx,
        ks: u32,
        mods: Mods,
        repeat: bool,
    ) -> bool {
        let Some(root) = self
            .w
            .items
            .get(&item)
            .map(|i| i.root)
            .filter(|r| *r != NIL && *r != focused)
        else {
            return false;
        };
        if !self.w.gate_lists(root) {
            return false;
        }
        let Some(h) = self.w.rows.handlers.get(&root) else {
            return false;
        };
        let (key_mods, key) = (h.key_mods.clone(), h.key.clone());
        key_mods.is_some_and(|f| f(&mut self.w, root, ks, mods, repeat))
            || key.is_some_and(|f| f(&mut self.w, root, ks, repeat))
    }

    fn focus_next(&mut self, n: NodeIdx, back: bool, seq: InputSeq) {
        let item = self.w.rows.item[n as usize];
        let order = self.w.focus_order(item);
        let Some(i) = order.iter().position(|x| *x == n) else {
            self.w
                .set_focus(if back { order.last() } else { order.first() }.copied());
            return;
        };
        let k = order.len();
        if ((back && i == 0) || (!back && i + 1 == k))
            && !self.w.modals.contains(&item)
            && !self.w.tab_kept.contains(&item)
        {
            self.tab_out = Some(lince_wire::TabOut { item, back, seq });
            return;
        }
        self.w.set_focus(Some(
            order[if back { (i + k - 1) % k } else { (i + 1) % k }],
        ));
    }

    /// Runs an edit on field `n` and carries out what it asks for.
    fn edit_field(
        &mut self,
        n: NodeIdx,
        f: impl FnOnce(&mut crate::text::field::Field, &mut TextSys) -> Edit,
        seq: InputSeq,
    ) {
        if !self.w.accepts_input(n) {
            return;
        }
        let (edit, item) = {
            let World {
                fields, text, rows, ..
            } = &mut self.w;
            let Some(fs) = fields.get_mut(&n) else {
                return;
            };
            (f(&mut fs.field, text), rows.item[n as usize])
        };
        if matches!(edit, Edit::View | Edit::Text(_) | Edit::Cut(..)) {
            self.w.reveal_caret(n);
        }
        match edit {
            Edit::None => {}
            Edit::View => self.w.field_changed(n),
            Edit::Text(sp) => {
                self.w.field_edited(n, &sp);
                self.w.field_changed(n);
            }
            Edit::Submit => {
                if let Some(a) = self.w.fields.get(&n).and_then(|f| f.on_submit.clone()) {
                    self.run_action(&a, n);
                }
            }
            Edit::FocusNext(back) => self.focus_next(n, back, seq),
            Edit::Blur => self.w.set_focus(None),
            Edit::Copy(t) => self.offer_selection(t),
            Edit::Cut(t, sp) => {
                self.offer_selection(t);
                self.w.field_edited(n, &sp);
                self.w.field_changed(n);
            }
            Edit::Paste => {
                let _ = (item, seq);
                self.w.paste_into_field(n);
            }
            Edit::Undo => self.w.field_history(n, true),
            Edit::Redo => self.w.field_history(n, false),
        }
    }

    fn offer_selection(&mut self, t: String) {
        self.w.copy_text(&t);
    }

    fn ime(&mut self, _item: ItemId, ev: &ImeEvent) {
        let Some((_, n)) = self.w.focus else {
            return;
        };
        if !self.w.accepts_input(n) {
            return;
        }
        if !self.w.fields.contains_key(&n) {
            if let ImeEvent::Commit { text } = ev
                && let Some(h) = self.w.rows.handlers.get(&n).and_then(|h| h.text.clone())
            {
                h(&mut self.w, n, text);
            }
            return;
        }
        self.edit_field(n, |f, sys| f.ime(sys, ev), self.covers_input);
    }

    fn context_menu(&mut self, target: NodeIdx, point: Option<[f32; 2]>) -> bool {
        let mut n = target;
        while n != NIL && self.w.rows.is_live(n) {
            if let Some(open) = self.w.rows.handlers.get(&n).and_then(|h| h.context.clone()) {
                if !self.w.gate_lists(n) || !self.w.accepts_input(target) {
                    return false;
                }
                open(&mut self.w, target, point);
                return true;
            }
            if self.w.fields.contains_key(&n) {
                break;
            }
            let parent = self.w.rows.parent[n as usize];
            if parent == n {
                break;
            }
            n = parent;
        }
        false
    }

    /// A pointer event on a control (C12.3): a press acts only on the control that was displayed
    /// — the node must exist with the binding generation the Stage saw — or on nothing, and
    /// then its release is dropped with it.
    fn pointer(
        &mut self,
        item: ItemId,
        n: NodeIdx,
        bind_gen: u32,
        kind: PointerKind,
        local: [f32; 2],
        mods: Mods,
    ) {
        match kind {
            PointerKind::Context => {
                if self.w.rows.is_live(n)
                    && self.w.rows.ver[n as usize] == bind_gen
                    && self.w.rows.item[n as usize] == item
                    && self.w.gate_allows(n)
                {
                    self.context_menu(n, Some(self.w.node_local(n, local)));
                }
            }
            PointerKind::Press { button, clicks } => {
                let valid = self.w.rows.is_live(n)
                    && self.w.rows.ver[n as usize] == bind_gen
                    && self.w.rows.item[n as usize] == item;
                if !valid || !self.w.accepts_input(n) {
                    self.w.stats.presses_dropped += 1;
                    self.dropped_press.push((item, button));
                    return;
                }
                self.w.cancel_press();
                self.w.pressed = Some((item, n));
                self.w.repaint_press();
                self.w.native_event(n, crate::NativeEvent::Pressed);
                self.w.drag_press(item, n, local);
                self.w.held_press(item, n, local);
                if self.w.rows.handlers.get(&n).is_some_and(|h| h.focusable) {
                    self.w.set_focus(Some(n));
                }
                if let Some(h) = self.w.rows.handlers.get(&n).and_then(|h| h.press.clone()) {
                    let p = self.w.node_local(n, local);
                    h(&mut self.w, n, p, clicks, mods);
                }
                if let Some(fs) = self.w.fields.get(&n) {
                    let l = self.w.layout_of(n);
                    let p = self.w.node_local(n, local);
                    let (x, y) = (p[0] - l.padding[0] + fs.line_scroll, p[1] - l.padding[1]);
                    let shift = mods.has(Mods::SHIFT);
                    let on_selection = clicks == 1 && !shift && {
                        let World { fields, text, .. } = &mut self.w;
                        fields
                            .get_mut(&n)
                            .is_some_and(|fs| fs.field.on_selection(text, x, y))
                    };
                    if on_selection {
                        self.w.field_drag_press(item, n, local, [x, y]);
                    } else {
                        self.edit_field(
                            n,
                            |f, sys| f.press(sys, x, y, clicks, shift),
                            self.covers_input,
                        );
                    }
                }
            }
            PointerKind::Release { button } => {
                self.w.held_end(true);
                if let Some((f, at)) = self.w.drag_press_over()
                    && self.w.fields.contains_key(&f)
                {
                    self.edit_field(
                        f,
                        |fld, sys| fld.press(sys, at[0], at[1], 1, false),
                        self.covers_input,
                    );
                }
                if let Some(i) = self.dropped_press.iter().position(|p| *p == (item, button)) {
                    self.dropped_press.remove(i);
                    return;
                }
                self.w.repaint_press();
                let pressed = self.w.pressed.take();
                if let Some((_, old)) = pressed {
                    let released = pressed == Some((item, n))
                        && self.w.accepts_input(n)
                        && self.w.rows.ver[n as usize] == bind_gen;
                    self.w.native_event(
                        old,
                        if released {
                            crate::NativeEvent::Released
                        } else {
                            crate::NativeEvent::Cancelled
                        },
                    );
                }
                if pressed == Some((item, n))
                    && self.w.rows.is_live(n)
                    && self.w.rows.ver[n as usize] == bind_gen
                    && let Some(a) = self.w.rows.handlers.get(&n).and_then(|h| h.click.clone())
                {
                    self.run_action(&a, n);
                }
            }
            PointerKind::Cancel => {
                self.w.cancel_press();
                let _ = self.w.drag_press_over();
                self.w.held_end(false);
            }
            PointerKind::Motion => {
                self.w.drag_motion(item, n, local);
                self.w.held_motion(item, n, local);
            }
            PointerKind::Wheel { steps, delta } => {
                let valid = self.w.rows.is_live(n)
                    && self.w.rows.ver[n as usize] == bind_gen
                    && self.w.rows.item[n as usize] == item;
                if !valid || !self.w.accepts_input(n) {
                    return;
                }
                if let Some(g) = self.w.scroll_groups.group_of(n) {
                    self.w.scroll_group_by(g, delta);
                } else if let Some(h) = self.w.rows.handlers.get(&n).and_then(|h| h.wheel.clone()) {
                    h(&mut self.w, n, steps);
                }
            }
            _ => {}
        }
    }

    fn access_action(&mut self, item: ItemId, n: NodeIdx, action: AccessAction) {
        if !self.w.rows.is_live(n) || self.w.rows.item[n as usize] != item {
            return;
        }
        if !matches!(action, AccessAction::Blur | AccessAction::ScrollIntoView)
            && (!self.w.gate_allows(n) || !self.w.accepts_input(n))
        {
            return;
        }
        match action {
            AccessAction::Click => {
                if let Some(a) = self.w.rows.handlers.get(&n).and_then(|h| h.click.clone()) {
                    self.run_action(&a, n);
                }
            }
            AccessAction::Focus => self.w.set_focus(Some(n)),
            AccessAction::Blur => self.w.set_focus(None),
            AccessAction::SetValue(v) => {
                let seq = self.covers_input;
                self.edit_field(
                    n,
                    |f, sys| {
                        f.key(sys, keysym::LOWER_A, Mods(Mods::CTRL), None);
                        f.insert_text(sys, &v, Source::Typing)
                    },
                    seq,
                );
            }
            AccessAction::ScrollIntoView => {
                let mut p = self.w.rows.parent[n as usize];
                let mut child = n;
                while p != NIL {
                    if self.w.lists.contains_key(&p) {
                        let idx = self.w.lists.get(&p).and_then(|l| {
                            l.rows
                                .iter()
                                .find(|(_, r)| r.root == child)
                                .map(|(i, _)| *i)
                        });
                        if let Some(i) = idx {
                            self.w.list_scroll_to(p, i);
                        }
                        break;
                    }
                    child = p;
                    p = self.w.rows.parent[p as usize];
                }
            }
        }
    }

    /// The input-method state of the focused field, when it changed (C12.2, R10).
    fn ime_state(&mut self) -> Option<Option<ImeState>> {
        if !self.w.ime_dirty {
            return None;
        }
        self.w.ime_dirty = false;
        let Some((item, n)) = self.w.focus else {
            return Some(None);
        };
        if !self.w.accepts_input(n) {
            return Some(None);
        }
        let l = self.w.layout_of(n);
        let World {
            fields, text, rows, ..
        } = &mut self.w;
        let Some(fs) = fields.get_mut(&n) else {
            return Some(None);
        };
        let a = fs.field.ime_area(text);
        let caret = [
            a[0] + l.padding[0] - fs.line_scroll,
            a[1] + l.padding[1],
            a[2] - a[0],
            a[3] - a[1],
        ];
        let surrounding = if fs.field.secret {
            None
        } else {
            Some(fs.field.surrounding())
        };
        Some(Some(ImeState {
            item,
            node: rows.inner[n as usize],
            caret,
            surrounding,
            multiline: fs.field.multiline,
            secret: fs.field.secret,
        }))
    }

    /// Lays out every item marked for layout that is being shown, then brings list rows into
    /// existence; repeats while that creates new work (rows built this turn are laid out this
    /// turn).
    fn layout(&mut self) {
        if !self.w.area_fields.is_empty() {
            self.w.touch_owing_fields();
        }
        if self.w.lists_owe() {
            let owing: Vec<(NodeIdx, ItemId)> = self
                .w
                .lists
                .iter()
                .filter(|(_, l)| !l.owed.is_empty())
                .map(|(n, _)| (*n, self.w.rows.item[*n as usize]))
                .collect();
            for (n, item) in owing {
                if self
                    .w
                    .items
                    .get(&item)
                    .is_some_and(|it| it.root != NIL && it.size[0] > 0.0)
                {
                    self.w.layout_dirty.insert(item);
                } else if let Some(l) = self.w.lists.get_mut(&n) {
                    l.owed.clear();
                }
            }
        }
        for _ in 0..4 {
            let items: Vec<ItemId> = self.w.layout_dirty.drain().collect();
            if items.is_empty() && self.w.area_touched.is_empty() {
                break;
            }
            let mut created = false;
            for item in items {
                let Some(it) = self.w.items.get(&item) else {
                    continue;
                };
                if it.root == NIL || it.size[0] <= 0.0 {
                    continue;
                }
                let (root, size) = (it.root, it.size);
                let got = crate::layout::layout_root(&mut self.w, root, size);
                if !self.w.terms.is_empty() {
                    self.w.terms_sized(item);
                }
                let natural = (got != size).then_some(got);
                if let Some(it) = self.w.items.get_mut(&item)
                    && it.natural != natural
                {
                    it.natural = natural;
                    it.serial_dirty = true;
                    self.w.items_dirty.insert(item);
                }
                let lists: Vec<NodeIdx> = self
                    .w
                    .lists
                    .keys()
                    .copied()
                    .filter(|l| self.w.rows.item[*l as usize] == item)
                    .collect();
                for l in lists {
                    created |= crate::list::materialise(&mut self.w, l);
                }
            }
            for f in std::mem::take(&mut self.w.area_touched) {
                created |= crate::field_rows::materialise(&mut self.w, f);
            }
            if created {
                self.w.flush();
            }
        }
    }

    /// One turn after the input of this turn was handled (`05e` §1 steps 2–7). Returns the
    /// transaction, if anything changed or input must be acknowledged.
    pub fn turn(&mut self) -> Option<Box<Txn>> {
        self.open_step();
        self.take_wanted();
        self.turn += 1;
        self.w.prune_receipts(self.turn);
        #[cfg(feature = "measure")]
        let mut rec = TurnRec {
            turn: self.turn,
            t_begin: self.w.now_ns,
            ..Default::default()
        };
        let t0 = now_ns();
        self.w.now_ns = t0;
        let runs0 = self.w.rt.stats.runs;
        self.w.flush();
        // A virtual circuit can be paused indefinitely. Its clock must
        // neither suspend the budget for UI work nor spend it in one step.
        let deadline = real_ns() + BUS_BUDGET_NS;
        while let Some(env) = self.bus.pop_front() {
            self.ran = true;
            self.w.apply_envelope(&env);
            if real_ns() > deadline {
                break;
            }
        }
        self.dyn_receipts();
        let (finished, posted) = (self.w.jobs.stats.finished, self.w.jobs.stats.posted);
        self.w.jobs_landed();
        self.ran |= self.w.jobs.stats.finished != finished || self.w.jobs.stats.posted != posted;
        self.ran |= self.w.run_timers(now_ns());
        self.w.flush();
        let t_flush = now_ns();
        let now = t_flush;
        let w = &self.w;
        self.releasing
            .retain(|i| w.items.get(i).is_some_and(|it| it.release_at.is_some()));
        let mut expired: Vec<ItemId> = self
            .releasing
            .iter()
            .copied()
            .filter(|i| {
                self.w
                    .items
                    .get(i)
                    .is_some_and(|it| it.release_at.is_some_and(|t| now >= t))
            })
            .collect();
        expired.sort_unstable();
        for id in expired {
            self.releasing.remove(&id);
            if let Some(it) = self.w.items.get_mut(&id) {
                it.release_at = None;
            }
            self.w.release_item(id);
        }
        self.w.images_landed();
        self.w.terms_poll();
        let ran = std::mem::take(&mut self.ran) || self.w.rt.stats.runs != runs0;
        if ran && !self.w.turn_end.is_empty() {
            for h in self.w.turn_end.clone() {
                h(&mut self.w);
            }
            self.w.flush();
        }
        self.layout();
        if let Some(n) = self.w.pending_reveal.take() {
            let margin = if self.w.focus.is_some_and(|(_, node)| node == n)
                && self.w.shows_ring_when_focused(n)
            {
                self.w.ring_extent(n).max(0.)
            } else {
                0.
            };
            self.w.scroll_into_view(n, margin);
        }
        if self.w.images.down_at.is_some_and(|t| now >= t) {
            self.w.images.ask = true;
        }
        self.w.images_ask();
        #[cfg(feature = "measure")]
        {
            rec.t_layout = now_ns();
        }
        let mut txn = self.txn_pool.pop().unwrap_or_default();
        publish(&mut self.w, &mut txn);
        self.w.flush_previews();
        self.w.resolve_popup_anchors();
        txn.shell.append(&mut self.w.shell);
        txn.access.append(&mut self.access_clicks);
        txn.ime = self.ime_state();
        txn.focused = self.w.focus_moved.take();
        txn.tab_out = self.tab_out.take();
        self.w
            .text
            .take_defs(&mut txn.font_defs, &mut txn.glyph_defs);
        self.w.late_face_poll();
        self.w.flush_text_ops();
        if let Some(a) = &mut self.access {
            a.update(&mut self.w);
        }
        let t_publish = now_ns();
        #[cfg(feature = "measure")]
        {
            rec.t_flush = t_flush;
            rec.t_publish = t_publish;
            rec.runs = self.w.rt.stats.runs - runs0;
            rec.chunks = txn.items.iter().map(|u| u.chunks.len() as u32).sum();
            rec.covers_input = self.covers_input;
            rec.t_handlers = t0;
            self.turns_total += 1;
            self.busy_ns += t_publish.saturating_sub(t0);
            if self.records.len() >= 8192 {
                self.records.drain(..4096);
            }
            self.records.push(rec);
        }
        self.front = 0;
        if self.w.step_rows > 0 {
            let post = t_publish
                .saturating_sub(t_flush)
                .saturating_sub(self.w.step_build_ns)
                / self.w.step_rows as u64;
            self.w.row_post_ns =
                ((self.w.row_post_ns * 3 + post) / 4).clamp(crate::list::ROW_POST_MIN_NS, 200_000);
        }
        self.w.step_started = 0;
        if txn.is_empty() && self.covers_input <= self.published_input {
            self.txn_pool.push(txn);
            return None;
        }
        #[cfg(feature = "measure")]
        {
            self.txns_total += 1;
        }
        self.published_input = self.covers_input;
        txn.turn = self.turn;
        txn.covers_input = self.covers_input;
        Some(txn)
    }

    /// One unit of deferred work (step 8): builds waiting items until 0.5 ms have passed.
    /// Returns whether more items wait.
    pub fn unit(&mut self) -> bool {
        self.take_wanted();
        let t0 = real_ns();
        let mut waiting = Vec::new();
        while let Some(item) = self.deferred.pop_front() {
            match self.due(item, t0) {
                None => {
                    self.queued.remove(&item);
                }
                Some(false) => waiting.push(item),
                Some(true) => {
                    self.queued.remove(&item);
                    self.w.build_item(item);
                    self.ran = true;
                }
            }
            if real_ns() - t0 >= UNIT_NS {
                break;
            }
        }
        for item in waiting.into_iter().rev() {
            self.deferred.push_front(item);
        }
        self.items_due()
    }

    /// Whether `item` should be built at `now`: `None` if it is no longer demanded Live,
    /// `Some(false)` while its Live demand is younger than the promotion dwell.
    fn due(&self, item: ItemId, now: u64) -> Option<bool> {
        let it = self.w.items.get(&item).filter(|i| i.demand == Lod::Live)?;
        Some(
            it.live_at
                .is_none_or(|t| now.saturating_sub(t) >= self.sched.promote_dwell_ns),
        )
    }

    /// Whether some deferred item can be built (or dropped) now.
    fn items_due(&self) -> bool {
        let now = real_ns();
        self.deferred
            .iter()
            .any(|&i| self.due(i, now) != Some(false))
    }

    /// Whether deferred work can be done now: an item to build, or list rows owed (C-123), which
    /// the next turn builds.
    pub fn deferred_due(&self) -> bool {
        self.items_due() || self.w.lists_owe() || self.w.fields_owe()
    }

    /// When the next waiting item's dwell ends on CLOCK_MONOTONIC.
    fn next_due(&self) -> Option<u64> {
        self.deferred
            .iter()
            .filter_map(|i| {
                self.w
                    .items
                    .get(i)?
                    .live_at
                    .map(|t| t.saturating_add(self.sched.promote_dwell_ns))
            })
            .min()
    }

    /// Whether deferred work waits.
    pub fn has_work(&self) -> bool {
        self.deferred_due()
            || !self.w.wants_build.is_empty()
            || !self.bus.is_empty()
            || self.w.rt.pending()
            || self.w.images.has_done()
            || self.w.jobs.has_done()
            || self.w.terms_due()
            || self.w.next_timer().is_some_and(|t| t <= now_ns())
    }

    /// Items declared with Live demand already given (C-44) wait for a build like any other.
    fn take_wanted(&mut self) {
        for id in std::mem::take(&mut self.w.wants_build) {
            if self.queued.insert(id) {
                self.deferred.push_back(id);
            }
        }
    }

    /// Runs the thread until `UiEvent::Stop` (the real loop over the wire rings and the bus).
    pub fn run(mut self, mut ends: ContentEnds, mut bus: Option<crate::bus::BusEnds>) -> Content {
        if bus.as_ref().is_some_and(|b| b.access.is_some()) && self.access.is_none() {
            self.attach_access();
        }
        self.w.images.start_workers(&ends.wake);
        self.w.jobs.start_workers(&ends.wake);
        self.w.wake = Some(ends.wake.clone());
        #[cfg(feature = "measure")]
        let label = ends.heartbeat.label("turn");
        #[cfg(feature = "measure")]
        let unit_label = ends.heartbeat.label("deferred unit");
        while !self.stop {
            ends.wake.arm();
            let bus_empty = bus.as_ref().is_none_or(|b| {
                b.rx.is_empty() && b.access_actions.as_ref().is_none_or(|a| a.is_empty())
            });
            if ends.ui_rx.is_empty() && ends.dyn_rx.is_empty() && bus_empty && !self.has_work() {
                ends.heartbeat.end();
                let spilled = (ends.txn_tx.spilled() + ends.dyn_tx.spilled() > 0)
                    .then(|| now_ns() + 1_000_000);
                match self
                    .releasing
                    .iter()
                    .filter_map(|i| self.w.items.get(i)?.release_at)
                    .chain(self.w.next_timer())
                    .chain(spilled)
                    .chain(self.w.images.down_at)
                    .map(timer_ns)
                    .chain(self.next_due())
                    .min()
                {
                    Some(t) => std::thread::park_timeout(std::time::Duration::from_nanos(
                        t.saturating_sub(real_ns()).max(1_000_000),
                    )),
                    None => std::thread::park(),
                }
            }
            ends.wake.disarm();
            #[cfg(feature = "measure")]
            ends.heartbeat.begin(label, now_ns());
            ends.txn_tx.flush();
            ends.dyn_tx.flush();
            while let Some(m) = ends.free_rx.recv() {
                self.free(m);
            }
            while let Some(ev) = ends.ui_rx.recv() {
                // A release can run an expensive action. Publish the pressed
                // button before consuming a release already waiting on the ring.
                let press = match &ev {
                    UiEvent::Pointer { kind: PointerKind::Press { .. }, node, .. } => Some(node.0),
                    _ => None,
                };
                self.handle(ev);
                if self.stop || press.is_some_and(|n| self.w.pressed_button(n)) {
                    break;
                }
            }
            while let Some(ev) = ends.dyn_rx.recv() {
                self.dynamics(ev);
            }
            if let Some(b) = &mut bus {
                while let Some(env) = b.rx.recv() {
                    self.bus.push_back(env);
                }
                let mut actions = Vec::new();
                if let Some(rx) = &mut b.access_actions {
                    while let Some(a) = rx.recv() {
                        actions.push(a);
                    }
                }
                for a in actions {
                    self.access_request(a);
                }
            }
            if let Some(t) = self.turn() {
                ends.txn_tx.send(t);
            }
            self.send_out(&mut ends, &mut bus);
            while ends.ui_rx.is_empty() && !self.stop && self.deferred_due() {
                #[cfg(feature = "measure")]
                ends.heartbeat.begin(unit_label, now_ns());
                let t0 = real_ns();
                while self.unit()
                    && ends.ui_rx.is_empty()
                    && real_ns() - t0 < self.sched.units_per_txn_ns
                {}
                if let Some(t) = self.turn() {
                    ends.txn_tx.send(t);
                }
                self.send_out(&mut ends, &mut bus);
            }
        }
        ends.heartbeat.end();
        self
    }

    /// Requests for the backend and commands for Dynamics leave after each turn.
    fn send_out(&mut self, ends: &mut ContentEnds, bus: &mut Option<crate::bus::BusEnds>) {
        for c in self.w.dyn_out.drain(..) {
            ends.dyn_tx.send(c);
        }
        if let Some(b) = bus {
            if !self.w.store.out.is_empty() {
                let route = self.w.ext::<crate::bus::CellRoute>();
                for (index, r) in self.w.store.out.drain(..).enumerate() {
                    if let Some(route) = &route {
                        let source = self.w.store.outgoing_sources.remove(&index);
                        if let Some(r) = (route.0)(source.as_deref(), r) {
                            (b.req)(r);
                        }
                    } else {
                        (b.req)(r);
                    }
                }
                self.w.store.outgoing_sources.clear();
            }
            for (sub, rev) in self.w.store.acked.drain(..) {
                if let Some(a) = &b.acked {
                    a(sub, rev);
                }
            }
            if let Some(sink) = &mut b.access {
                for u in self
                    .access
                    .as_mut()
                    .map(|a| std::mem::take(&mut a.updates))
                    .unwrap_or_default()
                {
                    sink(u);
                }
            }
        }
    }

    /// An action from assistive technology, addressed to an AccessKit node id (the Program's
    /// adapter thread): resolved to its row and run through the same handlers as input. A focus
    /// change it makes reaches the Stage in the transaction as usual.
    pub fn access_request(&mut self, req: accesskit::ActionRequest) {
        let Some(n) = self
            .access
            .as_ref()
            .and_then(|a| a.resolve(req.target_node))
        else {
            return;
        };
        self.ran = true;
        if !self.w.rows.is_live(n) {
            return;
        }
        let item = self.w.rows.item[n as usize];
        let value = match &req.data {
            Some(accesskit::ActionData::Value(v)) => Some(v.clone()),
            _ => None,
        };
        if matches!(
            req.action,
            accesskit::Action::Click
                | accesskit::Action::Focus
                | accesskit::Action::SetValue
                | accesskit::Action::ReplaceSelectedText
                | accesskit::Action::SetTextSelection
        ) && !self.w.gate_allows(n)
        {
            return;
        }
        let previous = self.w.store.input_item.replace(item);
        self.access_request_at(req, item, n, value);
        self.w.store.input_item = previous;
    }

    fn access_request_at(
        &mut self,
        req: accesskit::ActionRequest,
        item: ItemId,
        n: NodeIdx,
        value: Option<Box<str>>,
    ) {
        match req.action {
            accesskit::Action::Click => {
                self.access_clicks.push((item, lince_wire::NodeRef(n)));
                self.access_action(item, n, AccessAction::Click)
            }
            accesskit::Action::Focus => self.access_action(item, n, AccessAction::Focus),
            accesskit::Action::Blur => self.access_action(item, n, AccessAction::Blur),
            accesskit::Action::SetValue => {
                if let Some(v) = value {
                    self.access_action(item, n, AccessAction::SetValue(v));
                }
            }
            accesskit::Action::ReplaceSelectedText => {
                if let Some(v) = value {
                    let seq = self.covers_input;
                    self.edit_field(n, |f, sys| f.insert_text(sys, &v, Source::Dictation), seq);
                }
            }
            accesskit::Action::ScrollIntoView => {
                self.access_action(item, n, AccessAction::ScrollIntoView)
            }
            accesskit::Action::SetTextSelection => {
                if let Some(accesskit::ActionData::SetTextSelection(sel)) = req.data {
                    let seq = self.covers_input;
                    self.edit_field(n, |f, sys| f.select_from_access(sys, &sel), seq);
                }
            }
            accesskit::Action::ScrollDown | accesskit::Action::ScrollUp => {
                let down = req.action == accesskit::Action::ScrollDown;
                if let Some(l) = self.w.lists.get_mut(&n) {
                    let rows = (self.w.rows.lbox[n as usize].h / 24.0).max(1.0) as u32;
                    let top = (l.offset / 24.0) as u32;
                    let to = if down {
                        (top + rows).min(l.count.saturating_sub(1))
                    } else {
                        top.saturating_sub(rows)
                    };
                    self.w.list_scroll_to(n, to);
                }
            }
            _ => {}
        }
    }

    /// Attaches an assistive-technology client (the Program's AccessKit adapter thread): the
    /// next turn builds the whole tree, later turns only what changed.
    pub fn attach_access(&mut self) {
        self.access = Some(crate::access::Access::attach(false));
        let all: Vec<NodeIdx> = (0..self.w.rows.live.len() as u32)
            .filter(|n| self.w.rows.is_live(*n))
            .collect();
        self.w.sem_dirty.extend(all);
    }

    /// The tree updates produced since the last call, oldest first, for the adapter.
    pub fn take_access_updates(&mut self) -> Vec<accesskit::TreeUpdate> {
        self.access
            .as_mut()
            .map(|a| std::mem::take(&mut a.updates))
            .unwrap_or_default()
    }

    /// The store, for the Program to drain requests from.
    pub fn store(&mut self) -> &mut Store {
        &mut self.w.store
    }
}
