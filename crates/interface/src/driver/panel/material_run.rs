//! Inspect the actual material revision, mass and velocity on a kernel-stepped body.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_dynamics::{
    BodySpec, DynamicsDomain, Pose, TICK_NS, WorldCmd, WorldSettings, material_transition::Policy,
};
use lince_wire::stepping::Stepping;
use std::{cell::RefCell, rc::Rc};
pub(super) struct Run {
    domain: DynamicsDomain,
    revision: u64,
    mass: f64,
    description: String,
}
impl Default for Run {
    fn default() -> Self {
        let settings = WorldSettings {
            damping: 0.,
            ..WorldSettings::default()
        };
        let mut d = DynamicsDomain::new("Material transition", 139, settings);
        d.push(WorldCmd::AddBody {
            row: 1,
            spec: BodySpec::card(0., 0., 10., 10.),
        });
        d.push(WorldCmd::ReviseMaterial {
            row: 1,
            revision: 1,
        });
        d.push(WorldCmd::AdoptMaterial {
            row: 1,
            revision: 1,
            mass: 2.,
            policy: Policy::Restart,
        });
        d.push(WorldCmd::Hold {
            row: 1,
            target: Pose::flat(0., 0.),
        });
        d.push(WorldCmd::Release {
            row: 1,
            vel: Some([40., 0., 0.]),
            cancel: false,
        });
        d.advance_to(TICK_NS);
        Self {
            domain: d,
            revision: 1,
            mass: 2.,
            description: "Original 2 kg body".into(),
        }
    }
}
impl Run {
    fn step(&mut self) {
        self.domain
            .advance_to(self.domain.now().saturating_add(TICK_NS));
    }
    fn action(&mut self, a: &str) {
        if a == "Advance one tick" {
            self.step();
            return;
        }
        if a == "Revise material" {
            self.revision += 1;
            self.mass = if self.mass == 2. { 4. } else { 2. };
            self.domain.push(WorldCmd::ReviseMaterial {
                row: 1,
                revision: self.revision,
            });
            self.description = format!(
                "Requested mass {} kg at revision {}",
                self.mass, self.revision
            );
            self.step();
            return;
        }
        let revision = if a == "Deliver obsolete result" {
            self.revision.saturating_sub(1)
        } else {
            self.revision
        };
        let policy = match a {
            "Restart" => Policy::Restart,
            "Defer" => Policy::Defer,
            "Keep pinned" => Policy::Pin,
            _ => Policy::PreserveMomentum,
        };
        let w = self.domain.world();
        let before = w.vel(1).map(|v| v.lin[0]).unwrap_or_default();
        let mass = w.material_state(1).map(|(_, m)| m).unwrap_or_default();
        self.domain.push(WorldCmd::AdoptMaterial {
            row: 1,
            revision,
            mass: self.mass,
            policy,
        });
        self.step();
        self.description = format!(
            "Submitted revision {revision} · {policy:?} · pre-step momentum {:.4} kg·units/s",
            mass * f64::from(before)
        );
    }
}
pub(super) fn show(w: &mut World, parent: NodeIdx, run: &Rc<RefCell<Run>>, revision: Signal<u64>) {
    let b = run.borrow();
    look::label(
        w,
        parent,
        look::TITLE,
        look::INK,
        "Running material adoption",
    );
    let world = b.domain.world();
    look::paragraph(w, parent, look::BODY, look::INK, &b.description);
    if let (Some((s, mass)), Some(p), Some(v)) =
        (world.material_state(1), world.pose(1), world.vel(1))
    {
        look::paragraph(
            w,
            parent,
            look::BODY,
            look::INK,
            &format!(
                "Master tick {} · requested {} · active {} · model epoch {} · {:?}\nMass {mass:.3} kg · x {:.4} units · velocity {:.4} units/s",
                world.tick(),
                s.requested,
                s.active,
                s.epoch,
                s.decision,
                p.pos[0],
                v.lin[0]
            ),
        );
    }
    drop(b);
    let row = look::wrap_row(w, parent);
    for label in [
        "Advance one tick",
        "Revise material",
        "Preserve momentum",
        "Restart",
        "Defer",
        "Keep pinned",
        "Deliver obsolete result",
    ] {
        let run = run.clone();
        look::button(w, row, label, move |w| {
            run.borrow_mut().action(label);
            let next = w.get(revision) + 1;
            w.set(revision, next);
        });
    }
}
