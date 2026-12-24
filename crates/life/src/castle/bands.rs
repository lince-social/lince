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

pub const FALL: f32 = 72.0;
pub const LEAVE_NS: u64 = 700_000_000;
pub const OMEGA: f32 = 12.0;

pub const DIAL: u8 = 0;
pub const SEAM: u8 = 1;
pub const CURSOR: u8 = 2;

struct BandNode {
    scope: ScopeId,
    node: NodeIdx,
    lane: u16,
    from_ms: i64,
    leaving: Option<TimerId>,
}

#[derive(Default)]
pub struct Bands {
    nodes: HashMap<(u8, RowKey), BandNode>,
    known: [HashSet<RowKey>; 3],
    drawn: [bool; 3],
}

pub struct Shown {
    pub key: RowKey,
    pub lane: u16,
    pub from_ms: i64,
    pub timed: bool,
    pub strokes: Vec<Stroke>,
}

#[derive(Clone, Copy)]
pub struct Motion<'a> {
    pub g: &'a Geometry,
    pub look: &'a Look,
    pub epoch: u64,
}

fn outside(g: &Geometry, look: &Look, lane: u16) -> [f32; 6] {
    match g.mode {
        Mode::Coiled => {
            let r = (g.radius() + face::lane_offset(look, lane)).max(1.0);
            Ease::scaled((r + FALL) / r, g.centre())
        }
        Mode::Straight => Ease::moved([0.0, FALL]),
    }
}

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

fn reach(look: &Look, lane: u16) -> f32 {
    FALL + face::lane_offset(look, lane) + look.band
}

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
