//! The slider (parity SL): a track with a thumb and a readout of the value, over a range with a
//! step and a number of decimals. Every value it takes is snapped to the range's steps.
//!
//! Keys on the focused track: Left or Down one step less, Right or Up one step more, Page Down and
//! Page Up ten steps, Home the start, End the end. The wheel over it moves it by steps.
//!
//! Dragging is the Stage's (`05k`, stage DS-33): the track is one value region
//! (`Handlers::value`). A press puts the value under the pointer, the Stage moves the thumb itself
//! in the frame the pointer moves, with no round trip, and Content takes each new fraction (at most
//! once per turn), snaps it to the steps and shows it in the readout and the filled part of the
//! line (lince-workspace DECISIONS.md EL-07).

use crate::look::{self, INK, SURFACE, TRACK};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Handlers, NodeIdx, NodeKind, Role, Semantics, ValueHandler, ValueSpec};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::world::World;
use std::rc::Rc;
use std::sync::Arc;

/// Height of the track's row and of the readout.
pub const HEIGHT: f32 = 36.0;
/// The thumb's diameter.
pub const THUMB: f32 = 16.0;
/// The track and its readout share the resting control edge.
const OUTLINE: Visual = Visual {
    border: look::LINE,
    border_colour: look::BORDER,
    ..Visual::NONE
};
/// Most steps the Stage rounds a drag to; a finer range is dragged continuously and snapped here.
pub const MAX_STEPS: f64 = 10_000.0;
const PAGE_UP: u32 = 0xff55;
const PAGE_DOWN: u32 = 0xff56;

/// A slider's range (the product's `SliderSand`).
#[derive(Clone, Debug, PartialEq)]
pub struct SliderDef {
    pub start: f64,
    pub end: f64,
    pub step: f64,
    /// Decimals shown and kept: 0–6.
    pub decimals: u8,
    /// After the number in the readout ("%", " ms").
    pub suffix: Arc<str>,
}

impl SliderDef {
    pub fn new(start: f64, end: f64, step: f64, decimals: u8, suffix: &str) -> SliderDef {
        SliderDef {
            start,
            end,
            step,
            decimals,
            suffix: suffix.into(),
        }
    }

    /// Finite bounds with the end above the start, a positive step no finer than the decimals
    /// shown, at most six decimals.
    pub fn valid(&self) -> bool {
        self.start.is_finite()
            && self.end.is_finite()
            && (self.end - self.start).is_finite()
            && self.end > self.start
            && self.step.is_finite()
            && self.step > 0.0
            && self.decimals <= 6
            && self.step >= 10f64.powi(-i32::from(self.decimals)) - f64::EPSILON
    }

    /// `v` clamped to the range and rounded to the nearest step from the start, then to the
    /// decimals; the end itself is always reachable. `None` for an invalid range or value.
    pub fn snap(&self, v: f64) -> Option<f64> {
        if !self.valid() || !v.is_finite() {
            return None;
        }
        let v = v.clamp(self.start, self.end);
        if v == self.end {
            return Some(self.end);
        }
        let steps = ((v - self.start) / self.step).round();
        let f = 10f64.powi(i32::from(self.decimals));
        Some((((self.start + steps * self.step) * f).round() / f).clamp(self.start, self.end))
    }

    /// The readout of `v`: its decimals, then the suffix.
    pub fn format(&self, v: f64) -> String {
        format!("{:.*}{}", usize::from(self.decimals), v, self.suffix)
    }

    /// Where `v` lies along the range, 0–1.
    pub fn fraction(&self, v: f64) -> f64 {
        if self.end > self.start {
            ((v - self.start) / (self.end - self.start)).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The value at fraction `f` of the range, snapped (`None` for an invalid range).
    pub fn at(&self, f: f64) -> Option<f64> {
        self.snap(self.start + f.clamp(0.0, 1.0) * (self.end - self.start))
    }

    /// The steps the Stage rounds a drag to: the range's steps when they divide it into at most
    /// [`MAX_STEPS`] equal ones, so the thumb stops where the value can be; else 0 (continuous).
    pub fn drag_steps(&self) -> u32 {
        let n = (self.end - self.start) / self.step;
        if n.is_finite() && (1.0..=MAX_STEPS).contains(&n) && (n - n.round()).abs() < 1e-6 {
            n.round() as u32
        } else {
            0
        }
    }
}

/// A slider titled `title` (its accessible name) over `def`, showing and setting `value`. The
/// value is snapped at once; an invalid range builds nothing and returns `None`. Returns the track.
pub fn slider(
    w: &mut World,
    parent: NodeIdx,
    title: &str,
    def: SliderDef,
    value: Signal<f64>,
) -> Option<NodeIdx> {
    let first = w.untrack(|w| w.get(value));
    let snapped = def.snap(first).or_else(|| def.snap(def.start))?;
    if snapped != first {
        w.set(value, snapped);
    }
    let def = Rc::new(def);
    let row = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.0))
            .gaps(look::ROW_GAP[0], look::ROW_GAP[1])
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let mut tl = LayoutStyle {
        dir: Dir::Free,
        ..LayoutStyle::default()
    }
    .w(Sizing::Fill(1.0))
    .h(Sizing::Fixed(HEIGHT + 2.0 * look::LINE));
    tl.min[0] = 80.0 + 2.0 * look::LINE;
    let track = w.node(row, NodeKind::Box, tl, OUTLINE);
    let line = w.node(
        track,
        NodeKind::Box,
        LayoutStyle {
            free_pos: [0.0, (HEIGHT - THUMB) * 0.5],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(THUMB))
                .align(Align::Start, Align::Centre)
        },
        Visual::NONE,
    );
    let part = |w: &mut World, colour: u32| {
        let p = w.node(
            line,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(0.5))
                .h(Sizing::Fixed(THUMB))
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        w.node(
            p,
            NodeKind::Box,
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(2.0)),
            Visual {
                fill: colour,
                ..Visual::NONE
            },
        );
        p
    };
    let filled = part(w, TRACK);
    let thumb = w.owner_node(
        line,
        NodeKind::Box,
        LayoutStyle::default().fixed(THUMB, THUMB),
        Visual {
            fill: INK,
            radius: THUMB * 0.5,
            ..Visual::NONE
        },
    );
    let empty = part(w, TRACK);
    let d = def.clone();
    w.effect(move |w| {
        let f = d.fraction(w.get(value)) as f32;
        let (a, b) = (f.max(1e-4), (1.0 - f).max(1e-4));
        w.set_layout(
            filled,
            LayoutStyle::column()
                .w(Sizing::Fill(a))
                .h(Sizing::Fixed(THUMB))
                .align(Align::Start, Align::Centre),
        );
        w.set_layout(
            empty,
            LayoutStyle::column()
                .w(Sizing::Fill(b))
                .h(Sizing::Fixed(THUMB))
                .align(Align::Start, Align::Centre),
        );
    });
    w.semantics(
        track,
        Semantics {
            role: Role::Slider,
            name: Some(title.into()),
            ..Default::default()
        },
    );
    let d = def.clone();
    w.effect(move |w| {
        let v = w.get(value);
        if let Some(sem) = w.rows.semantics.get_mut(&track) {
            sem.value = Some(d.format(v).into());
            sem.range = Some([v, d.start, d.end, d.step]);
        }
        w.sem_dirty.insert(track);
    });
    let d = def.clone();
    let nudge = Rc::new(move |w: &mut World, by: f64, to: Option<f64>| {
        let cur = w.untrack(|w| w.get(value));
        if let Some(v) = d.snap(to.unwrap_or(cur + by)) {
            w.set(value, v);
        }
    });
    let span = def.end - def.start;
    let step = def.step;
    let (start, end) = (def.start, def.end);
    let k = nudge.clone();
    let key: lince_content::rows::KeyHandler = Rc::new(move |w: &mut World, _n, ks, _repeat| {
        match ks {
            keysym::LEFT | keysym::DOWN => k(w, -step, None),
            keysym::RIGHT | keysym::UP => k(w, step, None),
            PAGE_DOWN => k(w, -(10.0 * step).max(span / 10.0), None),
            PAGE_UP => k(w, (10.0 * step).max(span / 10.0), None),
            keysym::HOME => k(w, 0.0, Some(start)),
            keysym::END => k(w, 0.0, Some(end)),
            _ => return false,
        }
        true
    });
    let wheel: lince_content::rows::WheelHandler =
        Rc::new(move |w: &mut World, _n, steps: [f32; 2]| {
            let s = if steps[1] != 0.0 { steps[1] } else { steps[0] };
            nudge(w, -(s as f64) * step, None);
        });
    let d = def.clone();
    let dragged: ValueHandler = Rc::new(move |w: &mut World, _n, f: [f32; 2], _phase| {
        w.set_focus(Some(track));
        if let Some(v) = d.at(f64::from(f[0]))
            && w.peek(value) != Some(v)
        {
            w.set(value, v);
        }
    });
    let h: &mut Handlers = w.rows.handlers.entry(track).or_default();
    h.focusable = true;
    h.key = Some(key);
    h.value = Some((
        ValueSpec {
            axes: [true, false],
            steps: [def.drag_steps(), 0],
            thumb: Some(thumb),
        },
        dragged,
    ));
    let item = w.rows.item[track as usize];
    // A wheel target consumes scroll even if its handler returns immediately.
    // Only publish one in a scrolling form while the slider owns focus.
    let mut owner = parent;
    while owner != lince_content::rows::NIL
        && !matches!(
            w.rows.kind[owner as usize],
            NodeKind::Scroll | NodeKind::List
        )
    {
        owner = w.rows.parent[owner as usize];
    }
    if owner == lince_content::rows::NIL {
        w.rows.handlers.entry(track).or_default().wheel = Some(wheel);
    } else {
        w.effect(move |w| {
            let focused = w.focus_tracked() == Some(track);
            let h = w.rows.handlers.entry(track).or_default();
            if focused != h.wheel.is_some() {
                h.wheel = focused.then(|| wheel.clone());
                w.hit_dirty.insert(item);
            }
        });
    }
    w.hit_dirty.insert(item);
    let outline = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row().min_h(HEIGHT + 2.0 * look::LINE),
        OUTLINE,
    );
    let rb = w.node(
        outline,
        NodeKind::Box,
        LayoutStyle {
            padding: [8.0, 0.0, 8.0, 0.0],
            min: [68.0, 0.0],
            ..LayoutStyle::row()
                .min_h(HEIGHT)
                .align(Align::Centre, Align::Centre)
        },
        Visual {
            fill: SURFACE,
            border: look::LINE,
            border_colour: look::TRACK,
            ..Visual::NONE
        },
    );
    let d = def.clone();
    let reading = look::value_label(
        w,
        rb,
        LayoutStyle::default(),
        look::INPUT,
        INK,
        &format!("{title} value"),
        move |w| d.format(w.get(value)).into(),
    );
    look::copyable_output(w, reading);
    Some(track)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_snap_to_steps_and_support_decimal_precision() {
        let int = SliderDef::new(0.0, 100.0, 5.0, 0, "");
        for (input, expected) in [
            (-5.0, 0.0),
            (2.0, 0.0),
            (3.0, 5.0),
            (98.0, 100.0),
            (110.0, 100.0),
        ] {
            assert_eq!(int.snap(input), Some(expected), "{input}");
        }
        let float = SliderDef::new(-1.0, 1.0, 0.01, 2, "");
        assert_eq!(float.snap(0.126), Some(0.13));
        assert_eq!(float.snap(-0.126), Some(-0.13));
        assert_eq!(int.snap(f64::NAN), None);
        for bad in [
            SliderDef {
                step: 0.0,
                ..int.clone()
            },
            SliderDef {
                end: 0.0,
                ..int.clone()
            },
            SliderDef {
                start: f64::NEG_INFINITY,
                ..int.clone()
            },
            SliderDef {
                decimals: 7,
                ..int.clone()
            },
            SliderDef::new(0.0, 1.0, 0.001, 2, ""),
        ] {
            assert!(!bad.valid(), "{bad:?}");
        }
        assert_eq!(
            SliderDef {
                end: 99.0,
                ..int.clone()
            }
            .snap(99.0),
            Some(99.0)
        );
        assert_eq!(int.at(0.52), Some(50.0));
        assert_eq!(int.at(1.4), Some(100.0));
        assert_eq!(int.drag_steps(), 20);
        assert_eq!(float.drag_steps(), 200);
        assert_eq!(
            SliderDef {
                end: 99.0,
                ..int.clone()
            }
            .drag_steps(),
            0
        );
        assert_eq!(
            SliderDef::new(0.0, 1.0, 1e-6, 6, "").drag_steps(),
            0,
            "too fine: continuous"
        );
        assert_eq!(SliderDef::new(0.0, 100.0, 1.0, 0, "%").format(50.0), "50%");
        assert_eq!(float.format(0.5), "0.50");
    }
}
