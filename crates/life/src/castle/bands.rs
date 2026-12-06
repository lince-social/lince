//! The bands' own nodes, and how they move (TC37; the product's `time_castle/motion.rs`; stage
//! DS-131).
//!
//! Each band is an owner node under its layer — the dial (a band that rests on it turns with it)
//! the seam (clipped work) or the cursor (queued work and past points) — so the Stage can move a band by
//! itself: [`World::ease`] gives a node a start and an end, and the Stage writes it on the way;
//! nothing here runs per frame and nothing is encoded for a move.
//!
//! - **A new band falls in** from [`FALL`] px outside while it fades in. On a dial "outside" is a
//!   larger radius: the band's arc scaled about the face's centre; on a timeline it is further
//!   below the line.
//! - **A band that leaves** falls out and fades the same way, and its node is kept for
//!   [`LEAVE_NS`] before it goes.
//! - **A band whose lane or time changes** starts from its old place: its arc at the old lane's
//!   radius, or turned back to the old time (a timeline: moved).
//! - A band that only changes layer (work that starts running goes from the dial to the seam) is
//!   the same band: it moves at once. So does everything at the first drawing of a face, and with
//!   "Card physics: off".
//!
//! What it does not do: a band that returns while it is still falling out falls in again from
//! outside, not from where it was.

use super::face::{self, Look};
use super::geometry::{Geometry, Mode};
use lince_content::bus::RowKey;
use lince_content::reactive::{RtExt, ScopeId};
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::{Ease, Stroke, TimerId, World};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;
use std::rc::Rc;

/// How far outside its lane a band starts falling in, and ends falling out, px (TC37).
pub const FALL: f32 = 72.0;
/// How long a leaving band's node is kept (TC37: 700 ms).
pub const LEAVE_NS: u64 = 700_000_000;
/// The spring of a band's move: done in about 0.7 s.
pub const OMEGA: f32 = 12.0;

/// The layers that hold bands.
pub const DIAL: u8 = 0;
pub const SEAM: u8 = 1;
pub const CURSOR: u8 = 2;

/// One band's node.
struct BandNode {
    /// The scope that owns the node: disposing it takes the node away.
    scope: ScopeId,
    node: NodeIdx,
    lane: u16,
    /// The entry's own start: a change is a move in time.
    from_ms: i64,
    /// Set while it falls out: the timer that takes it away.
    leaving: Option<TimerId>,
}

/// The bands' nodes of one face.
#[derive(Default)]
pub struct Bands {
    nodes: HashMap<(u8, RowKey), BandNode>,
    /// The entries that had a band in the window, on either layer, when each layer last looked:
    /// a band a layer shows for the first time is new only if that layer never saw it in the
    /// window.
    known: [HashSet<RowKey>; 3],
    /// Layers drawn once: at a layer's first drawing nothing moves.
    drawn: [bool; 3],
}

/// One band as a layer shows it now.
pub struct Shown {
    pub key: RowKey,
    pub lane: u16,
    /// The entry's own start, ms (not the band's, which is clipped at now).
    pub from_ms: i64,
    /// Whether its time is its own: queued work and past points go with the cursor, so a
    /// change of their time is no move (TC38).
    pub timed: bool,
    pub strokes: Vec<Stroke>,
}

/// What a move needs of the face: its geometry, its look, and the moment it starts (on the clock
/// the Stage reads, `World::now_ns`).
#[derive(Clone, Copy)]
pub struct Motion<'a> {
    pub g: &'a Geometry,
    pub look: &'a Look,
    pub epoch: u64,
}

/// The node's place moved `FALL` px outside lane `lane`: scaled about the centre on a dial,
/// further below the line on a timeline.
fn outside(g: &Geometry, look: &Look, lane: u16) -> [f32; 6] {
    match g.mode {
        Mode::Coiled => {
            let r = (g.radius() + face::lane_offset(look, lane)).max(1.0);
            Ease::scaled((r + FALL) / r, g.centre())
        }
        Mode::Straight => Ease::moved([0.0, FALL]),
    }
}

/// The node's place as it was in lane `old` when it is drawn in lane `new`.
fn in_lane(g: &Geometry, look: &Look, old: u16, new: u16) -> [f32; 6] {
    let (a, b) = (face::lane_offset(look, old), face::lane_offset(look, new));
    match g.mode {
        Mode::Coiled => Ease::scaled(
            (g.radius() + a).max(1.0) / (g.radius() + b).max(1.0),
            g.centre(),
        ),
        Mode::Straight => Ease::moved([0.0, a - b]),
    }
}

/// The node's place as it was when its entry started at `old` and it is drawn for `new`; `None`
/// when the two are more than an aperture apart (it jumps).
fn at_time(g: &Geometry, old: i64, new: i64) -> Option<[f32; 6]> {
    let part = old.saturating_sub(new) as f64 / g.aperture_ms.max(1) as f64;
    if part.abs() > 1.0 {
        return None;
    }
    Some(match g.mode {
        Mode::Coiled => Ease::turned(TAU * part, g.centre()),
        Mode::Straight => {
            let (a, b) = g.track();
            Ease::moved([(b[0] - a[0]) * part as f32, 0.0])
        }
    })
}

/// How far outside the face's box a band may show on its way, px.
fn reach(look: &Look, lane: u16) -> f32 {
    FALL + face::lane_offset(look, lane) + look.band
}

/// Brings layer `layer`'s band nodes (children of `parent`, owned by scopes under `host`) up to
/// what it shows now. `shown`: its bands; `window`: every entry with a band in the window now,
/// on either layer; `motion`: `None` with "Card physics: off" — everything happens at once.
#[allow(clippy::too_many_arguments, reason = "a layer's look is these things")]
pub fn sync(
    w: &mut World,
    st: &Rc<RefCell<Bands>>,
    layer: u8,
    parent: NodeIdx,
    host: ScopeId,
    shown: Vec<Shown>,
    window: &HashSet<RowKey>,
    motion: Option<Motion<'_>>,
) {
    let l = usize::from(layer);
    let first = !std::mem::replace(&mut st.borrow_mut().drawn[l], true);
    let keys: HashSet<RowKey> = shown.iter().map(|s| s.key).collect();
    let gone: Vec<RowKey> = st
        .borrow()
        .nodes
        .keys()
        .filter(|(l, k)| *l == layer && !keys.contains(k))
        .map(|(_, k)| *k)
        .collect();
    for key in gone {
        let leaves = motion.filter(|_| !window.contains(&key));
        let Some(m) = leaves else {
            let b = st.borrow_mut().nodes.remove(&(layer, key));
            if let Some(b) = b {
                drop_node(w, b);
            }
            continue;
        };
        let mut s = st.borrow_mut();
        let Some(b) = s.nodes.get_mut(&(layer, key)) else {
            continue;
        };
        if b.leaving.is_some() {
            continue;
        }
        let (node, lane) = (b.node, b.lane);
        let st2 = st.clone();
        b.leaving = Some(w.after(LEAVE_NS, move |w| {
            let gone = st2.borrow_mut().nodes.remove(&(layer, key));
            if let Some(b) = gone {
                drop_node(w, BandNode { leaving: None, ..b });
            }
        }));
        drop(s);
        w.ease(
            node,
            Some(Ease {
                from: Ease::PLACE,
                to: outside(m.g, m.look, lane),
                opacity: [1.0, 0.0],
                omega: OMEGA,
                epoch: m.epoch,
                reach: reach(m.look, lane),
            }),
        );
    }
    for s in shown {
        let had = st.borrow_mut().nodes.remove(&(layer, s.key));
        let had = match had {
            Some(b) if b.leaving.is_some() => {
                drop_node(w, b);
                None
            }
            other => other,
        };
        let known = st.borrow().known[l].contains(&s.key);
        let band = match had {
            Some(b) => {
                let from = match motion {
                    Some(m) if s.timed && b.from_ms != s.from_ms => {
                        at_time(m.g, b.from_ms, s.from_ms)
                    }
                    Some(m) if b.lane != s.lane => Some(in_lane(m.g, m.look, b.lane, s.lane)),
                    _ => None,
                };
                if let (Some(from), Some(m)) = (from, motion) {
                    w.ease(
                        b.node,
                        Some(Ease {
                            from,
                            to: Ease::PLACE,
                            opacity: [1.0, 1.0],
                            omega: OMEGA,
                            epoch: m.epoch,
                            reach: reach(m.look, b.lane.max(s.lane)),
                        }),
                    );
                }
                BandNode {
                    lane: s.lane,
                    from_ms: s.from_ms,
                    ..b
                }
            }
            None => {
                let scope = w.new_scope_in(host);
                let node = w.within(scope, |w| {
                    w.owner_node(
                        parent,
                        NodeKind::Box,
                        LayoutStyle::default()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fill(1.0)),
                        Visual::NONE,
                    )
                });
                if let Some(m) = motion.filter(|_| !first && !known) {
                    w.ease(
                        node,
                        Some(Ease {
                            from: outside(m.g, m.look, s.lane),
                            to: Ease::PLACE,
                            opacity: [0.0, 1.0],
                            omega: OMEGA,
                            epoch: m.epoch,
                            reach: reach(m.look, s.lane),
                        }),
                    );
                }
                BandNode {
                    scope,
                    node,
                    lane: s.lane,
                    from_ms: s.from_ms,
                    leaving: None,
                }
            }
        };
        w.set_strokes(band.node, Rc::from(s.strokes));
        st.borrow_mut().nodes.insert((layer, s.key), band);
    }
    st.borrow_mut().known[l].clone_from(window);
}

/// Takes a band's node away, and the timer that would have.
fn drop_node(w: &mut World, b: BandNode) {
    if let Some(t) = b.leaving {
        w.cancel_timer(t);
    }
    if w.rt.scope_alive(b.scope) {
        w.dispose(b.scope);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dial() -> Geometry {
        Geometry {
            mode: Mode::Coiled,
            size: [400.0, 300.0],
            now_ms: 0,
            aperture_ms: 3_600_000,
            phase: 0.0,
        }
    }

    /// Where an affine over the node's box puts a point.
    fn put(a: &[f32; 6], p: [f32; 2]) -> [f32; 2] {
        [
            a[0] * p[0] + a[2] * p[1] + a[4],
            a[1] * p[0] + a[3] * p[1] + a[5],
        ]
    }

    #[test]
    fn a_time_change_turns_a_dial_band_back_about_the_centre() {
        let g = dial();
        let a = at_time(&g, 0, 900_000).expect("within an aperture");
        let c = g.centre();
        let top = [c[0], c[1] - 100.0];
        let p = put(&a, top);
        assert!(
            (p[0] - (c[0] - 100.0)).abs() < 1e-3 && (p[1] - c[1]).abs() < 1e-3,
            "{p:?}"
        );
        let q = put(&a, c);
        assert!(
            (q[0] - c[0]).abs() < 1e-3 && (q[1] - c[1]).abs() < 1e-3,
            "the centre stays: {q:?}"
        );
        assert!(
            at_time(&g, 0, 2 * 3_600_000 + 1).is_none(),
            "more than an aperture apart: a jump"
        );
    }

    #[test]
    fn a_timeline_band_moves_along_the_line_and_falls_below_it() {
        let g = Geometry {
            mode: Mode::Straight,
            ..dial()
        };
        let a = at_time(&g, 0, 1_800_000).expect("within an aperture");
        assert!(
            (a[4] + 180.0).abs() < 1e-2 && a[5] == 0.0 && a[..4] == Ease::PLACE[..4],
            "{a:?}"
        );
        let look = Look::default();
        assert_eq!(outside(&g, &look, 0), Ease::moved([0.0, FALL]));
    }

    #[test]
    fn a_dial_band_falls_from_a_larger_radius_about_the_centre() {
        let g = dial();
        let look = Look::default();
        let r = g.radius() + face::lane_offset(&look, 2);
        let a = outside(&g, &look, 2);
        let c = g.centre();
        let p = put(&a, [c[0] + r, c[1]]);
        assert!(
            (p[0] - (c[0] + r + FALL)).abs() < 1e-2 && (p[1] - c[1]).abs() < 1e-3,
            "{p:?}"
        );
        let b = in_lane(&g, &look, 2, 0);
        let r0 = g.radius() + face::lane_offset(&look, 0);
        let q = put(&b, [c[0], c[1] - r0]);
        assert!((q[1] - (c[1] - r)).abs() < 1e-2, "{q:?}");
    }
}
