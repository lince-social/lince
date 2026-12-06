//! The Physical rig page (stage 142): the B41 mechanism rig (Base, Link, Tip) mapped to two
//! bodies with mass, limits, motors and a floor, driven by the arm's "Walk" clip retargeted to
//! the rig. Switch between Animation, Motors and Passive and read the joint angles, the contact,
//! each handoff's jumps; try an incompatible map and see it refused and the last valid pose
//! recovered.
use std::{cell::RefCell, rc::Rc};

use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_dynamics::articulation::{
    Articulation, Controller, MECHANISM_MAP, RigJoint, mechanism_chain,
};
use lince_dynamics::{DT, TICK_NS};
use lince_wire::stepping::{Stepping, Time};
use lince_world::math::{Quat, Vec3};
use lince_world::motion::{Axis, Clip, Map, fixture, retarget};
use lince_world::skin::Rig;

pub const TITLE: &str = "Physical rig";

/// One millisecond, ns: the half-width of the authored rate's difference.
const MS: Time = 1_000_000;

/// The world rig's joints as they stand at rest, in the rig's space.
fn rig_joints(rig: &Rig) -> Vec<RigJoint> {
    rig.rest_world()
        .iter()
        .zip(&rig.joints)
        .map(|(x, j)| {
            let axis = x.rotation.rotate(Vec3::Z);
            let t = x.translation;
            RigJoint {
                name: j.name.clone(),
                parent: j.parent.map(usize::from),
                origin: [t.x, t.y, t.z].map(f64::from),
                axis: [axis.x, axis.y, axis.z].map(f64::from),
            }
        })
        .collect()
}

/// The mechanism rig with its Link turned a quarter turn about x: its hinge no longer bends in
/// the mechanism's plane.
fn turned_rig() -> Rig {
    let mut rig = fixture::mechanism();
    if let Some(link) = rig.joints.get_mut(1) {
        link.rest.rotation = Quat::from_axis_angle(Vec3::X, 90f32.to_radians());
    }
    rig
}

pub struct Bench {
    rig: Rig,
    clip: Option<Clip>,
    a: Result<Articulation, String>,
    status: String,
}

impl Default for Bench {
    fn default() -> Self {
        let rig = fixture::mechanism();
        let map = Map::of(&[("Shoulder", "Base"), ("Elbow", "Link"), ("Wrist", "Tip")]);
        let (clip, status) = match retarget(
            &fixture::walk(),
            &lince_world::skin::fixture::rig(),
            &rig,
            &map,
        ) {
            Ok(clip) => (Some(clip), String::new()),
            Err(e) => (None, format!("Walk did not retarget to the mechanism: {e}")),
        };
        let a = Articulation::new(
            "mechanism",
            mechanism_chain(),
            &rig_joints(&rig),
            &MECHANISM_MAP,
        )
        .map_err(|e| e.to_string());
        Self {
            rig,
            clip,
            a,
            status,
        }
    }
}

/// The clip's Base and Link bends at `t` (degrees) and their rates (degrees per second).
fn sample(clip: Option<&Clip>, t: Time) -> ([f64; 2], [f64; 2]) {
    let Some(clip) = clip else {
        return ([0.0; 2], [0.0; 2]);
    };
    let at = |joint: u16, t: Time| {
        clip.channel(joint, Axis::Z)
            .map_or(0.0, |c| clip.value(c, t))
    };
    let mut bends = [0.0; 2];
    let mut rates = [0.0; 2];
    for (k, joint) in [0u16, 1].into_iter().enumerate() {
        bends[k] = at(joint, t);
        rates[k] = (at(joint, t + MS) - at(joint, t.saturating_sub(MS)))
            / (((t + MS) - t.saturating_sub(MS)) as f64 * 1e-9);
    }
    (bends, rates)
}

impl Bench {
    fn play(&mut self, seconds: f64) {
        let Ok(a) = &mut self.a else {
            return;
        };
        let steps = (seconds / DT).round() as u64;
        for _ in 0..steps {
            let next = a.now().saturating_add(TICK_NS);
            let (bends, rates) = sample(self.clip.as_ref(), next);
            if let Err(e) = a.set_rig_targets(&bends, &rates) {
                self.status = e.to_string();
                return;
            }
            a.advance_to(next);
        }
        self.status.clear();
    }

    fn switch(&mut self, to: Controller) {
        if let Ok(a) = &mut self.a {
            a.switch(to);
            self.status = format!("{} takes over at the next step.", to.name());
        }
    }

    fn remap(&mut self, rig: &Rig, pairs: &[(&str, usize)]) {
        let Ok(a) = &mut self.a else {
            return;
        };
        self.status = match a.remap(&rig_joints(rig), pairs) {
            Ok(()) => "Mapped Base to the upper link and Link to the lower.".into(),
            Err(e) => format!(
                "Refused: {e} Recovered the last valid pose from {:.2} s.",
                a.last_valid_at() as f64 * 1e-9
            ),
        };
    }
}

pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    let s = b.borrow();
    look::label(w, body, look::TITLE, look::INK, TITLE);
    let a = match &s.a {
        Ok(a) => a,
        Err(e) => {
            look::paragraph(w, body, look::BODY, look::INK, e);
            return;
        }
    };
    look::label(
        w,
        body,
        look::BODY,
        look::INK,
        &format!(
            "Controller {} · {:.2} s · recoveries {}",
            a.controller().name(),
            a.now() as f64 * 1e-9,
            a.recoveries()
        ),
    );
    let bends = a.rig_bends();
    let angles = a.angles();
    look::label(
        w,
        body,
        look::BODY,
        look::INK,
        &format!(
            "Base {:.1}° · Link {:.1}° · upper {:.1}° · lower {:.1}°",
            bends[0], bends[1], angles[0], angles[1]
        ),
    );
    let c = a.contact();
    look::label(
        w,
        body,
        look::BODY,
        look::INK,
        &if c.touching {
            format!(
                "Contact · touching · {:.1} N · {:.1} mm deep",
                c.normal,
                c.depth * 1000.0
            )
        } else {
            "Contact · clear".to_string()
        },
    );
    if let Some(h) = a.handoffs().last() {
        look::label(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "Handoff {} → {} at {:.2} s · pose jump {:.3} rad · rate jump {:.3} rad/s",
                h.from.name(),
                h.to.name(),
                h.at as f64 * 1e-9,
                h.pose_jump,
                h.rate_jump
            ),
        );
    }
    let map: Vec<String> = a
        .mapping()
        .joints
        .iter()
        .zip(&a.chain().links)
        .map(|(j, l)| {
            format!(
                "{j} → {} ({:.2} kg {}, {:.4} kg·m² {})",
                l.name,
                l.mass,
                l.mass_from.name(),
                l.inertia,
                l.inertia_from.name()
            )
        })
        .collect();
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::INK,
        &format!("Map {}", map.join(" · ")),
    );
    if a.blending() {
        look::paragraph(
            w,
            body,
            look::SMALL,
            look::INK,
            "Blending from physics to the clip",
        );
    }
    if !s.status.is_empty() {
        look::paragraph(w, body, look::SMALL, look::INK, &s.status);
    }
    let row = look::wrap_row(w, body);
    for label in [
        "Play 0.5 s",
        "Animation",
        "Motors",
        "Passive",
        "Map swapped links",
        "Map turned rig",
        "Restore map",
    ] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            {
                let mut s = b.borrow_mut();
                match label {
                    "Play 0.5 s" => s.play(0.5),
                    "Animation" => s.switch(Controller::Animation),
                    "Motors" => s.switch(Controller::Motors),
                    "Passive" => s.switch(Controller::Passive),
                    "Map swapped links" => {
                        let rig = s.rig.clone();
                        s.remap(&rig, &[("Link", 0), ("Base", 1)]);
                    }
                    "Map turned rig" => s.remap(&turned_rig(), &MECHANISM_MAP),
                    _ => {
                        let rig = s.rig.clone();
                        s.remap(&rig, &MECHANISM_MAP);
                    }
                }
            }
            let n = w.get(changed);
            w.set(changed, n.wrapping_add(1));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_world_rig_maps_and_the_turned_one_is_refused() {
        let mut b = Bench::default();
        assert!(b.status.is_empty(), "{}", b.status);
        assert!(b.clip.is_some(), "Walk retargets to the mechanism");
        b.play(0.5);
        b.switch(Controller::Motors);
        b.play(0.5);
        let a = b.a.as_ref().expect("the mechanism maps");
        assert_eq!(a.controller(), Controller::Motors);
        let h = a.handoffs().last().expect("a handoff");
        assert_eq!(h.pose_jump, 0.0);
        let before = a.state().q.clone();
        b.remap(&turned_rig(), &MECHANISM_MAP);
        assert!(b.status.starts_with("Refused: Link's axis"), "{}", b.status);
        let rig = b.rig.clone();
        b.remap(&rig, &[("Link", 0), ("Base", 1)]);
        assert!(
            b.status
                .starts_with("Refused: Base is not the child of the joint before it."),
            "{}",
            b.status
        );
        let a = b.a.as_ref().expect("still mapped");
        assert_eq!(a.state().q, before, "the last valid pose");
        assert_eq!(a.mapping().joints, ["Base", "Link"]);
    }
}
