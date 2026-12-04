//! Which target an ordered input acts on, when the scene changes between an event and its
//! handling (design: `04c` C12.2; `05d` §7). Pure logic: the Stage feeds it events and applied
//! transactions; it says where each event goes, now or later.
//!
//! - **F1** every key, button and scroll has one sequence number and acts on exactly one target.
//! - **F2** the target of an event is decided with every earlier event's focus effects applied:
//!   keys Content passed on after handing focus away (`FocusChange::at_seq`) are re-sent to the
//!   new target, in order, with their original times.
//! - **The barrier**: while native input is unanswered (`in_flight`), an ordered event bound for a
//!   target that is not native content waits in `hold`, in order, until the transaction that
//!   covers it is applied — or 50 ms, with an overrun record. Native-bound events never wait unless
//!   something is already waiting; pointer motion is not ordered and never waits.

use lince_wire::{InputSeq, ItemId, Ns, WindowId};
use std::collections::VecDeque;

/// Who keyboard input goes to (C12.1 `FocusTarget`, the parts this package has).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Target {
    #[default]
    None,
    /// A native item, a focus scope; which node inside it has focus is Content's state alone.
    Native(ItemId),
    /// A program window.
    Program(WindowId),
}

impl Target {
    pub fn is_native(&self) -> bool {
        matches!(self, Target::Native(_))
    }
}

/// An ordered event: a key, a button, a scroll.
#[derive(Clone, Debug, PartialEq)]
pub struct Ordered<E> {
    pub seq: InputSeq,
    pub time: Ns,
    /// Where a pointer event lands, decided by hit testing when it happened; `None` for events
    /// that follow the keyboard focus.
    pub at: Option<Target>,
    pub ev: E,
}

/// A routing decision.
#[derive(Clone, Debug, PartialEq)]
pub struct Delivery<E> {
    pub to: Target,
    pub event: Ordered<E>,
    /// Re-sent after Content handed focus away: it had gone to Content first, and Content will
    /// not act on it (key repeats among these are dropped by the caller).
    pub redelivered: bool,
}

/// Most events `hold` keeps (C12.2: a bounded queue of 256).
pub const HOLD_CAPACITY: usize = 256;
/// How long the barrier waits for Content before it gives up (with an overrun record).
pub const BARRIER_NS: Ns = 50_000_000;

/// The routing state of a seat.
#[derive(Debug)]
pub struct Router<E> {
    focus: Target,
    /// The target before the current native item took focus (`FocusRequest::Previous`).
    previous: Target,
    /// Ordered events sent to Content and not yet covered by a transaction: (event, sent at).
    in_flight: VecDeque<(Ordered<E>, Ns)>,
    hold: VecDeque<Ordered<E>>,
    /// The barrier gave up on Content this many times.
    pub overruns: u64,
}

impl<E> Default for Router<E> {
    fn default() -> Self {
        Router {
            focus: Target::None,
            previous: Target::None,
            in_flight: VecDeque::new(),
            hold: VecDeque::new(),
            overruns: 0,
        }
    }
}

impl<E: Clone> Router<E> {
    pub fn focus(&self) -> Target {
        self.focus
    }

    pub fn previous(&self) -> Target {
        self.previous
    }

    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    pub fn held(&self) -> usize {
        self.hold.len()
    }

    /// The Stage decides focus (a click, a binding, a workspace switch): it applies before the
    /// next event is routed.
    pub fn set_focus(&mut self, to: Target) {
        if to == self.focus {
            return;
        }
        if to.is_native() && !self.focus.is_native() {
            self.previous = self.focus;
        }
        self.focus = to;
    }

    /// An ordered event arrives: delivered now, or held behind unanswered native input.
    pub fn route(&mut self, ev: Ordered<E>, now: Ns, out: &mut Vec<Delivery<E>>) {
        if !self.hold.is_empty() {
            if self.hold.len() >= HOLD_CAPACITY {
                self.give_up(now, out);
            } else {
                self.hold.push_back(ev);
                return;
            }
        }
        self.dispatch(ev, now, out);
    }

    /// Routes one event against the current state; `false` if it had to wait (it is then at
    /// the back of `hold`).
    fn dispatch(&mut self, ev: Ordered<E>, now: Ns, out: &mut Vec<Delivery<E>>) {
        let to = ev.at.unwrap_or(self.focus);
        if to.is_native() {
            self.in_flight.push_back((ev.clone(), now));
            out.push(Delivery {
                to,
                event: ev,
                redelivered: false,
            });
        } else if self.in_flight.is_empty() {
            out.push(Delivery {
                to,
                event: ev,
                redelivered: false,
            });
        } else {
            self.hold.push_back(ev);
        }
    }

    /// A transaction was applied: it covers input up to `covers`, and may hand focus away from
    /// native content (`change`: the new target and the last input Content handled under the
    /// old focus). Re-sends what Content will not act on, then releases what waited.
    pub fn applied(
        &mut self,
        covers: InputSeq,
        change: Option<(Target, InputSeq)>,
        now: Ns,
        out: &mut Vec<Delivery<E>>,
    ) {
        if let Some((to, at_seq)) = change {
            self.set_focus(to);
            let mut keep = VecDeque::with_capacity(self.in_flight.len());
            for (ev, t) in self.in_flight.drain(..) {
                if ev.seq > at_seq && ev.at.is_none() {
                    let target = self.focus;
                    if target.is_native() {
                        keep.push_back((ev.clone(), now));
                    }
                    out.push(Delivery {
                        to: target,
                        event: ev,
                        redelivered: true,
                    });
                } else {
                    keep.push_back((ev, t));
                }
            }
            self.in_flight = keep;
        }
        self.in_flight.retain(|(ev, _)| ev.seq > covers);
        self.release(now, out);
    }

    /// Routes held events, in order, while nothing native is unanswered.
    fn release(&mut self, now: Ns, out: &mut Vec<Delivery<E>>) {
        while let Some(ev) = self.hold.pop_front() {
            let to = ev.at.unwrap_or(self.focus);
            if !to.is_native() && !self.in_flight.is_empty() {
                self.hold.push_front(ev);
                return;
            }
            self.dispatch(ev, now, out);
        }
    }

    fn give_up(&mut self, now: Ns, out: &mut Vec<Delivery<E>>) {
        self.overruns += 1;
        self.in_flight.clear();
        self.release(now, out);
    }

    /// Time passes: the barrier gives up 50 ms after the oldest unanswered native event was
    /// sent. Returns whether it gave up.
    pub fn tick(&mut self, now: Ns, out: &mut Vec<Delivery<E>>) -> bool {
        match self.deadline() {
            Some(at) if now >= at => {
                self.give_up(now, out);
                true
            }
            _ => false,
        }
    }

    /// When `tick` must run next: only while something waits.
    pub fn deadline(&self) -> Option<Ns> {
        if self.hold.is_empty() {
            return None;
        }
        self.in_flight.front().map(|(_, t)| t + BARRIER_NS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEM: Target = Target::Native(1);
    const PROGRAM: Target = Target::Program(9);

    /// A step of the model: who acts next.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Step {
        /// The Stage receives the next raw key.
        Key,
        /// Content handles the next native delivery in its queue.
        Content,
        /// The Stage applies the next transaction Content sent.
        Txn,
    }

    /// The model of `04c` C12.4, first case: keys k1, k2, k3; Content hands focus to a program
    /// while handling k1 (at_seq = 1). Sequential truth: k1 acts on native content, k2 and k3 on
    /// the program. Returns the target each key acted on.
    fn run(order: &[Step]) -> Vec<Vec<Target>> {
        let mut r: Router<u64> = Router::default();
        r.set_focus(ITEM);
        let mut acted: Vec<Vec<Target>> = vec![Vec::new(); 4];
        let mut out = Vec::new();
        let mut next_key = 1u64;
        let mut content_queue: VecDeque<Ordered<u64>> = VecDeque::new();
        let mut txns: VecDeque<(u64, Option<(Target, u64)>)> = VecDeque::new();
        let mut content_handed_off = false;
        let mut now = 0;
        let deliver = |out: &mut Vec<Delivery<u64>>,
                       cq: &mut VecDeque<Ordered<u64>>,
                       acted: &mut Vec<Vec<Target>>| {
            for d in out.drain(..) {
                match d.to {
                    Target::Native(_) => cq.push_back(d.event),
                    t => acted[d.event.ev as usize].push(t),
                }
            }
        };
        for &step in order {
            now += 1_000;
            match step {
                Step::Key => {
                    if next_key <= 3 {
                        r.route(
                            Ordered {
                                seq: next_key,
                                time: now,
                                at: None,
                                ev: next_key,
                            },
                            now,
                            &mut out,
                        );
                        next_key += 1;
                    }
                }
                Step::Content => {
                    if let Some(ev) = content_queue.pop_front() {
                        if !content_handed_off {
                            acted[ev.ev as usize].push(ITEM);
                            if ev.seq == 1 {
                                content_handed_off = true;
                                txns.push_back((1, Some((PROGRAM, 1))));
                                continue;
                            }
                        }
                        txns.push_back((ev.seq, None));
                    }
                }
                Step::Txn => {
                    if let Some((covers, change)) = txns.pop_front() {
                        r.applied(covers, change, now, &mut out);
                    }
                }
            }
            deliver(&mut out, &mut content_queue, &mut acted);
        }
        acted
    }

    /// Every order of the three actors, with enough steps for everything to finish.
    fn orders(len: usize) -> Vec<Vec<Step>> {
        let mut all = vec![Vec::new()];
        for _ in 0..len {
            let mut next = Vec::new();
            for o in &all {
                for s in [Step::Key, Step::Content, Step::Txn] {
                    let mut o = o.clone();
                    o.push(s);
                    next.push(o);
                }
            }
            all = next;
        }
        all
    }

    #[test]
    fn f1_f2_hold_over_every_interleaving_of_keys_and_a_hand_off_to_a_program() {
        let mut checked = 0;
        for order in orders(9) {
            let mut full = order.clone();
            for _ in 0..4 {
                full.extend_from_slice(&[Step::Key, Step::Content, Step::Txn]);
            }
            let acted = run(&full);
            assert_eq!(
                acted[1],
                vec![ITEM],
                "k1 acts on native content once: {order:?}"
            );
            assert_eq!(
                acted[2],
                vec![PROGRAM],
                "k2 acts on the program once: {order:?}"
            );
            assert_eq!(
                acted[3],
                vec![PROGRAM],
                "k3 acts on the program once: {order:?}"
            );
            checked += 1;
        }
        assert_eq!(checked, 3usize.pow(9));
    }

    #[test]
    fn a_press_on_a_program_waits_behind_unanswered_native_keys_then_goes_in_order() {
        let mut r: Router<&str> = Router::default();
        r.set_focus(ITEM);
        let mut out = Vec::new();
        r.route(
            Ordered {
                seq: 1,
                time: 0,
                at: None,
                ev: "a",
            },
            0,
            &mut out,
        );
        assert_eq!(out.len(), 1);
        out.clear();
        r.route(
            Ordered {
                seq: 2,
                time: 1,
                at: Some(PROGRAM),
                ev: "click",
            },
            1,
            &mut out,
        );
        r.route(
            Ordered {
                seq: 3,
                time: 2,
                at: None,
                ev: "b",
            },
            2,
            &mut out,
        );
        assert!(
            out.is_empty(),
            "nothing crosses while native input is unanswered"
        );
        assert_eq!(r.held(), 2);
        r.applied(1, None, 3, &mut out);
        let got: Vec<(Target, &str)> = out.iter().map(|d| (d.to, d.event.ev)).collect();
        assert_eq!(got, vec![(PROGRAM, "click"), (ITEM, "b")]);
    }

    #[test]
    fn the_barrier_gives_up_after_50_ms_with_an_overrun_record() {
        let mut r: Router<u8> = Router::default();
        r.set_focus(ITEM);
        let mut out = Vec::new();
        r.route(
            Ordered {
                seq: 1,
                time: 0,
                at: None,
                ev: 1,
            },
            0,
            &mut out,
        );
        r.route(
            Ordered {
                seq: 2,
                time: 0,
                at: Some(PROGRAM),
                ev: 2,
            },
            0,
            &mut out,
        );
        out.clear();
        assert_eq!(r.deadline(), Some(BARRIER_NS));
        assert!(!r.tick(BARRIER_NS - 1, &mut out));
        assert!(r.tick(BARRIER_NS, &mut out));
        assert_eq!((r.overruns, out.len(), out[0].to), (1, 1, PROGRAM));
        assert_eq!(r.deadline(), None, "nothing waits any more");
    }

    #[test]
    fn native_bound_events_never_wait_unless_something_already_waits() {
        let mut r: Router<u8> = Router::default();
        r.set_focus(ITEM);
        let mut out = Vec::new();
        for s in 1..=5 {
            r.route(
                Ordered {
                    seq: s,
                    time: 0,
                    at: None,
                    ev: s as u8,
                },
                0,
                &mut out,
            );
        }
        assert_eq!(out.len(), 5, "keys to native content stream through");
        assert_eq!(r.in_flight(), 5);
        r.applied(5, None, 1, &mut out);
        assert_eq!(r.in_flight(), 0);
    }

    #[test]
    fn previous_is_the_target_before_native_focus() {
        let mut r: Router<u8> = Router::default();
        r.set_focus(PROGRAM);
        r.set_focus(ITEM);
        r.set_focus(Target::Native(2));
        assert_eq!(r.previous(), PROGRAM);
    }
}
