//! One mechanical grip on a 3D shaft. The control and its expansion are
//! pinned at press. Pointer release cannot apply the final sample twice.
mod picture;

use super::{
    Bench, Value, ValuePhase, applied, clock, retouch,
    shaft::{self, Shaft, Turned},
};
use crate::driver::ailuros_project::{Castle, caption, studies::records};
use lince_content::{
    image::ImageFit,
    reactive::RtExt,
    rows::{NodeIdx, Role, Semantics, ValueHandler, ValueSpec},
    style::{LayoutStyle, Visual},
    world::World,
};
use lince_controls::look;
use picture::{H, W};
use std::{cell::RefCell, rc::Rc, sync::Arc};

struct Grip {
    x: f64,
    angle: f64,
    last: f64,
    binding: Option<Shaft>,
    control: Option<clock::Control>,
    gesture: Option<u32>,
}

impl Grip {
    fn new(b: &Bench, x: f64, angle: f64) -> Self {
        let binding = b.shaft.borrow().clone();
        let control = binding.as_ref().and_then(|s| {
            b.run
                .borrow()
                .controls()
                .iter()
                .find(|c| c.name == s.control && c.owner == s.owner)
                .cloned()
        });
        Self {
            x,
            angle,
            last: angle,
            binding,
            control,
            gesture: None,
        }
    }
    fn target(&self, x: f64) -> f64 {
        let span = self
            .binding
            .as_ref()
            .map_or(shaft::TRAVEL_DEG, |s| s.travel_deg);
        // One turn of the hand across 360 logical pixels spans the travel.
        // The two physical stops are distinct from the electrical limits.
        let pixels = ((x - self.x) * 4.).round() / 4.;
        (self.angle + span * pixels / 360.).clamp(0., span)
    }
    fn step(&mut self, b: &Bench, w: &mut World, x: f64) -> Result<(), String> {
        let degrees = self.target(x);
        if degrees == self.last {
            return Ok(());
        }
        self.last = degrees;
        if self.binding != *b.shaft.borrow() {
            return Err("Shaft binding changed. Release the knob and start a new turn.".into());
        }
        let Some(s) = self.binding.as_ref() else {
            let text = b.knob_body(w, degrees);
            w.set(b.said, Arc::from(text));
            return Ok(());
        };
        let c = self
            .control
            .as_ref()
            .ok_or("Choose a model control and bind its shaft.")?;
        let range = c
            .turn
            .as_ref()
            .ok_or("The binding requires a fraction control.")?;
        let accepted = {
            let mut run = b.run.borrow_mut();
            if !run.controls().contains(c)
                || self.gesture.is_some() && self.gesture != run.gesture_id()
            {
                return Err(
                    "The control changed during the gesture. Release and turn again.".into(),
                );
            }
            w.set(b.body_degrees, degrees);
            let value = match s.turn(degrees, range.min, range.max)? {
                Turned::Uncovered { fraction, min, max } => {
                    return Err(shaft::uncovered(degrees, fraction, min, max));
                }
                Turned::Fraction(fraction) => Value::Real(fraction),
            };
            if self.gesture.is_none() {
                run.begin(&s.control);
                self.gesture = run.gesture_id();
            }
            run.apply(&s.control, value, clock::POINTER)?
        };
        w.set(b.said, Arc::from(applied(c, &accepted)));
        w.set(b.shaft_note, Arc::from(s.text()));
        b.follow_knob(w);
        retouch(w, b.which);
        Ok(())
    }
    fn release(self, b: &Bench, w: &mut World) {
        if self.gesture.is_some() && b.run.borrow().gesture_id() == self.gesture {
            b.run.borrow_mut().end();
            b.restate_run(w);
        }
    }
}

impl Bench {
    pub(super) fn align_bound(&self, w: &mut World) {
        let Some(s) = self.shaft.borrow().clone() else { return };
        if !self.run.borrow().controls().iter().any(|c| c.name == s.control && c.owner == s.owner) {
            self.shaft.borrow_mut().take();
            w.set(self.shaft_note, Arc::from("The placement or model changed. Review it and bind the shaft again."));
            return;
        }
        self.align_body(w, &s.control);
    }

    /// Numeric settings follow the same binding, including reviewed reversals.
    pub(super) fn align_body(&self, w: &mut World, control: &str) {
        let bound = self.shaft.borrow();
        let Some(s) = bound.as_ref().filter(|s| s.control == control) else {
            return;
        };
        let run = self.run.borrow();
        if !run.control(control).is_ok_and(|c| c.owner == s.owner) {
            return;
        }
        let Some(Value::Real(f)) = run.setting(control) else {
            return;
        };
        if let Some(degrees) = s.angle_of(f) {
            w.set(self.body_degrees, degrees);
            w.set(self.shaft_note, Arc::from(s.text()));
        } else {
            w.set(self.shaft_note,Arc::from("The current position has no unique reviewed angle. Check the direction and measured taper."));
        }
    }
    fn track_reading(&self, degrees: f64) -> Result<super::live::wiper::Reading, String> {
        let binding = self.shaft.borrow();
        let s = binding.as_ref().ok_or("Bind a track first.")?;
        let run = self.run.borrow();
        let control = run.control(&s.control)?;
        if control.owner != s.owner {
            return Err("Review the replacement and bind the shaft again.".into());
        }
        let c = control.turn
            .as_ref()
            .ok_or("Review the shaft binding.")?;
        let Turned::Fraction(target) = s.turn(degrees, c.min, c.max)? else {
            return Err("The shaft is outside the electrical model's coverage.".into());
        };
        if !matches!(run.setting(&s.control),Some(Value::Real(f)) if (target-f).abs()<=1e-12) {
            return Err("The displayed angle has no matching accepted control.".into());
        }
        self.live
            .borrow()
            .as_ref()
            .map_err(Clone::clone)?
            .wiper(&s.control)
    }
}

fn watch(w: &mut World, b: &Bench) {
    let _ = w.get(b.said);
    let _ = w.get(b.controlled);
    let _ = w.get(b.solves);
    let _ = w.get(b.meter);
    let _ = w.get(b.supply);
    let _ = w.get(b.journal);
}

pub(super) fn controls(w: &mut World, parent: NodeIdx, v: &Rc<Castle>, b: &Rc<Bench>) {
    let b = b.clone();
    records::section(w, parent, v, "3D knob", move |w, p, _| {
        caption(
            w,
            p,
            "Choose the position under Behavior inputs, then Bind shaft. Drag the knob left or right. On the 270° shaft, 90 pixels is a quarter of the travel. A free body moves without turning the electrical control.",
        );
        let key = w.image_from_bytes(picture::initial().into());
        let image = w.image(
            p,
            LayoutStyle::default().fixed(W as f32, H as f32),
            Visual::NONE,
            key,
            ImageFit::Fill,
        );
        w.semantics(
            image,
            Semantics {
                role: Role::Image,
                name: Some("Shaft view".into()),
                ..Default::default()
            },
        );
        let grip: RefCell<Option<Grip>> = RefCell::default();
        let bench = b.clone();
        let handler: ValueHandler = Rc::new(
            move |w: &mut World, _: NodeIdx, at: [f32; 2], phase: ValuePhase| {
                let x = f64::from(at[0]) * f64::from(W);
                let y = f64::from(at[1]) * f64::from(H);
                if !x.is_finite() || !y.is_finite() {
                    return;
                }
                match phase {
                    ValuePhase::Begin => {
                        if let Some(previous) = grip.take() {
                            previous.release(&bench, w);
                        }
                        if picture::hit(x, y) {
                            grip.replace(Some(Grip::new(
                                &bench,
                                x,
                                w.peek(bench.body_degrees).unwrap_or(135.),
                            )));
                        }
                    }
                    ValuePhase::Move | ValuePhase::End => {
                        let Some(mut press) = grip.take() else {
                            return;
                        };
                        if let Err(why) = press.step(&bench, w, x) {
                            w.set(bench.shaft_note, Arc::from(why.as_str()));
                            w.set(bench.said, Arc::from(why));
                        }
                        if matches!(phase, ValuePhase::End) {
                            press.release(&bench, w);
                        } else {
                            grip.replace(Some(press));
                        }
                    }
                }
            },
        );
        w.rows.handlers.entry(image).or_default().value = Some((
            ValueSpec {
                axes: [true, true],
                ..Default::default()
            },
            handler,
        ));
        w.hit_dirty.insert(w.rows.item[image as usize]);
        let degrees = b.body_degrees;
        w.effect(move |w| {
            let angle = w.get(degrees);
            w.set_image_pixels(key, [W, H], picture::draw(angle).into());
        });
        let note = b.shaft_note;
        look::status(w, p, "Shaft pose", move |w| {
            format!("{:.4}° · {}", w.get(degrees), w.get(note)).into()
        });
        let bench = b.clone();
        let row = look::wrap_row(w, p);
        look::button(w, row, "Unbind shaft", move |w| {
            bench.shaft.borrow_mut().take();
            w.set(
                bench.shaft_note,
                Arc::from("Free body · no electrical binding"),
            );
            w.set(
                bench.said,
                Arc::from("Shaft released. Electrical settings retained."),
            );
        });
        let bench = b.clone();
        look::status(w, p, "Resistance updates", move |w| {
            let _ = w.get(bench.journal);
            let _ = w.get(bench.gesture);
            bench.run.borrow().batches().into()
        });
        for (i, title) in [
            "Wiper voltage",
            "Delivered supply current",
            "Wiper balance",
            "Wiper currents",
        ]
        .into_iter()
        .enumerate()
        {
            let bench = b.clone();
            look::status(w, p, title, move |w| {
                watch(w, &bench);
                match bench.track_reading(w.get(degrees)) {
                    Err(e) => e.into(),
                    Ok(r) => match i {
                        0 => format!("{:.9} V", r.volts),
                        1 => format!("{:.12} A", r.delivered_a),
                        2 => format!("{:.12} A", (r.entering_a - r.leaving_a).abs()),
                        _ => format!(
                            "Entering {:.9} A · leaving {:.9} A · meter {:.9} A",
                            r.entering_a, r.leaving_a, r.meter_a
                        ),
                    }
                    .into(),
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn turn_the_picked_body_then_type_the_inverse() {
        assert!(picture::hit(160., 88.));
        assert!(!picture::hit(5., 5.));
        let mut s = Shaft::bind("RV1 position", "track-1");
        let g = Grip {
            x: 160.,
            angle: 135.,
            last: 135.,
            binding: Some(s.clone()),
            control: None,
            gesture: None,
        };
        for (x, a, f) in [(70., 67.5, 0.25), (160., 135., 0.5), (250., 202.5, 0.75)] {
            assert_eq!(g.target(x), a);
            assert_eq!(s.turn(a, 0.01, 0.99).unwrap(), Turned::Fraction(f));
            assert_eq!(s.angle_of(f), Some(a));
        }
        for x in [-60., 400.] {
            assert!(matches!(
                s.turn(g.target(x), 0.01, 0.99),
                Ok(Turned::Uncovered { .. })
            ));
        }
        s.reverse();
        assert!(s.angle_of(0.75).is_none());
        assert!(s.turn(67.5, 0.01, 0.99).is_err());
        s.review();
        assert_eq!(s.angle_of(0.75), Some(67.5));
        s.reverse();
        s.measure(shaft::Taper::parse("P1", 240., "0:0, 40:0.5, 80:0.5, 240:1").unwrap());
        assert!(s.angle_of(0.5).is_none());
        assert_eq!(s.angle_of(0.75), Some(160.));
    }
}
