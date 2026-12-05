//! Each resident copy owns a uniquely addressed Dynamics domain and admission lease.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_dynamics::{BodySpec, DynamicsDomain, Pose, TICK_NS, WorldCmd, WorldSettings};
use lince_wire::stepping::Stepping;
use lince_worker::{Budget, Lease, Limits, MIB};
use std::{cell::RefCell, rc::Rc, time::Duration};

const LIMITS: Limits = Limits {
    memory: 8 * MIB,
    cores: 1,
    processes: 1,
    wall: Duration::from_secs(1),
};
struct Resident {
    domain: DynamicsDomain,
    paused: bool,
    work: u64,
    _lease: Lease,
}
pub struct Bench {
    slots: [Option<Resident>; 2],
    budget: Budget,
    status: String,
}
impl Default for Bench {
    fn default() -> Self {
        Self {
            slots: [None, None],
            budget: Budget::new(2 * LIMITS.memory, 2),
            status: String::new(),
        }
    }
}
#[derive(Clone, Copy)]
enum Action {
    Load,
    Advance,
    Pause,
    Unload,
    Together,
}
impl Bench {
    fn act(&mut self, i: usize, action: Action) {
        match action {
            Action::Load if self.slots[i].is_none() => {
                let Ok(lease) = self.budget.reserve(&LIMITS) else {
                    self.status = "Domain capacity exhausted".into();
                    return;
                };
                let mut d = DynamicsDomain::new(
                    if i == 0 { "A" } else { "B" },
                    i as u32 + 1,
                    WorldSettings::default(),
                );
                d.set_max_steps(4);
                d.push(WorldCmd::AddBody {
                    row: 1,
                    spec: BodySpec::card(0., 0., 40., 20.),
                });
                d.push(WorldCmd::Hold {
                    row: 1,
                    target: Pose::flat(400., 0.),
                });
                self.slots[i] = Some(Resident {
                    domain: d,
                    paused: false,
                    work: 0,
                    _lease: lease,
                });
            }
            Action::Advance => self.advance(i, 1),
            Action::Together => {
                self.advance(0, 1);
                self.advance(1, 2);
            }
            Action::Pause => {
                if let Some(s) = &mut self.slots[i] {
                    s.paused = !s.paused;
                }
            }
            Action::Unload => self.slots[i] = None,
            _ => {}
        }
    }
    fn advance(&mut self, i: usize, ticks: u64) {
        if let Some(s) = &mut self.slots[i] {
            if !s.paused {
                let a = s
                    .domain
                    .advance_to(s.domain.now().saturating_add(ticks * TICK_NS));
                s.work += u64::from(a.work);
            }
        }
    }
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    look::label(w, body, look::TITLE, look::INK, "Physical domains");
    let state = b.borrow();
    for (i, name) in ["A", "B"].into_iter().enumerate() {
        let row = look::wrap_row(w, body);
        for (label, a) in [
            ("Load", Action::Load),
            ("Advance", Action::Advance),
            ("Pause or resume", Action::Pause),
            ("Unload", Action::Unload),
        ] {
            control(w, row, &format!("{label} {name}"), b, changed, i, a);
        }
        match &state.slots[i] {
            None => {
                look::label(
                    w,
                    body,
                    look::BODY,
                    look::INK,
                    &format!("World {name} unloaded"),
                );
            }
            Some(s) => {
                let x = s.domain.world().pose(1).map(|p| p.pos[0]);
                let status = if s.paused {
                    "paused"
                } else if s.domain.next_due().is_none() {
                    "asleep"
                } else {
                    "active"
                };
                look::label(
                    w,
                    body,
                    look::BODY,
                    look::INK,
                    &format!(
                        "World {name} {status} · tick {} · work {} · x {:?}",
                        s.domain.now() / TICK_NS,
                        s.work,
                        x
                    ),
                );
            }
        }
    }
    control(
        w,
        body,
        "Advance A once and B twice",
        b,
        changed,
        0,
        Action::Together,
    );
    look::label(
        w,
        body,
        look::BODY,
        look::INK,
        &format!("Free domain slots {}", state.budget.free().cores),
    );
    if !state.status.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, &state.status);
    }
}
fn control(
    w: &mut World,
    row: NodeIdx,
    label: &str,
    b: &Rc<RefCell<Bench>>,
    changed: Signal<u64>,
    i: usize,
    a: Action,
) {
    let b = b.clone();
    look::button(w, row, label, move |w| {
        b.borrow_mut().act(i, a);
        let rev = w.get(changed);
        w.set(changed, rev + 1);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolation_pause_and_release() {
        let mut b = Bench::default();
        b.act(0, Action::Load);
        b.act(1, Action::Load);
        b.act(0, Action::Together);
        let first = b.slots[0].as_ref().unwrap().domain.world().pose(1).unwrap();
        b.act(0, Action::Pause);
        b.act(0, Action::Together);
        let a = b.slots[0].as_ref().unwrap();
        let c = b.slots[1].as_ref().unwrap();
        assert_eq!(a.domain.world().pose(1), Some(first));
        assert_eq!(a.domain.now(), TICK_NS);
        assert_eq!(c.domain.now(), 4 * TICK_NS);
        assert_eq!(c.work, 4);
        assert_eq!(a.work, 1);
        b.act(0, Action::Unload);
        assert_eq!(b.budget.free().cores, 1);
        b.act(1, Action::Unload);
        assert_eq!(b.budget.free().memory, 2 * LIMITS.memory);
    }
}
