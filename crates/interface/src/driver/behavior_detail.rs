//! Per-occurrence behavior policy and its Laboratory inspector on the native event kernel.
use lince_content::{reactive::RtExt, rows::NodeIdx, style::LayoutStyle, world::World};
use lince_controls::look;
use lince_kernel::{Activity, NodeId, Quantity, Refusal, devices};
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Policy {
    Full,
    Functional,
    Automatic,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Demand {
    policy: Policy,
    pixels: u32,
    cap: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Decision {
    full: bool,
    pixels: u32,
}
impl Demand {
    fn resolve(self) -> Decision {
        let full = match self.policy {
            Policy::Full => true,
            Policy::Functional => false,
            Policy::Automatic => self.pixels > 0,
        };
        Decision {
            full,
            pixels: if full { self.pixels.min(self.cap) } else { 0 },
        }
    }
}
struct Occurrence {
    node: NodeId,
    demand: Demand,
    admitted: Decision,
    resolutions: u64,
    coarse_mesh: bool,
}
impl Occurrence {
    fn change(&mut self, demand: Demand) {
        if self.demand != demand {
            self.demand = demand;
            self.admitted = demand.resolve();
            self.resolutions += 1;
        }
    }
}
struct Bench {
    activity: Activity,
    rows: [Occurrence; 2],
}
impl Bench {
    fn new() -> Result<Self, Refusal> {
        let mut activity = Activity::new("Occurrence policy", 64);
        let timer = Arc::new(devices::timer(
            Quantity::seconds(1.),
            Some(Quantity::seconds(1.)),
        )?);
        let a = activity.add("Lamp A", 1, timer.clone())?;
        let b = activity.add("Lamp B", 2, timer)?;
        Ok(Self {
            activity,
            rows: [(a, Policy::Automatic), (b, Policy::Full)].map(|(node, policy)| {
                let demand = Demand {
                    policy,
                    pixels: 0,
                    cap: 320 * 240 * 15,
                };
                Occurrence {
                    node,
                    demand,
                    admitted: demand.resolve(),
                    resolutions: 1,
                    coarse_mesh: false,
                }
            }),
        })
    }
    fn status(&self) -> String {
        self.rows.iter().enumerate().map(|(i,r)|format!(
            "Lamp {} · requested {:?} · effective {} · required timer output {:?} · clock {} ns · image {} px/s · {} mesh · resolved {}×",
            if i==0 {"A"}else{"B"},r.demand.policy,if r.admitted.full{"full"}else{"functional"},
            self.activity.state_of(r.node),self.activity.now(),r.admitted.pixels,if r.coarse_mesh{"coarse"}else{"full"},r.resolutions
        )).collect::<Vec<_>>().join("\n")
    }
}
pub(super) fn controls(w: &mut World, parent: NodeIdx) {
    let Ok(bench) = Bench::new() else {
        return;
    };
    let bench = Rc::new(RefCell::new(bench));
    let status = w.signal(Arc::<str>::from(bench.borrow().status()));
    let row = look::row(w, parent, 4.);
    for (index, label) in [
        "Lamp A policy",
        "Lamp B policy",
        "Lamp A mesh",
        "Step lamp timers",
        "Toggle image demand",
    ]
    .into_iter()
    .enumerate()
    {
        let bench = bench.clone();
        look::button(w, row, label, move |w| {
            let mut b = bench.borrow_mut();
            match index {
                0 | 1 => {
                    let r = &mut b.rows[index];
                    let mut d = r.demand;
                    d.policy = match d.policy {
                        Policy::Automatic => Policy::Full,
                        Policy::Full => Policy::Functional,
                        Policy::Functional => Policy::Automatic,
                    };
                    r.change(d);
                }
                2 => b.rows[0].coarse_mesh = !b.rows[0].coarse_mesh,
                3 => {
                    b.activity.step();
                }
                _ => {
                    let r = &mut b.rows[0];
                    let mut d = r.demand;
                    d.pixels = if d.pixels == 0 { 640 * 480 * 30 } else { 0 };
                    r.change(d);
                }
            }
            w.set(status, Arc::from(b.status()));
        });
    }
    look::value_label(
        w,
        parent,
        LayoutStyle::default(),
        look::SMALL,
        look::INK,
        "Behavior detail status",
        move |w| w.get(status),
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_one_timer_leaves_its_due_event_and_the_other_occurrence_intact() {
        let mut b = Bench::new().unwrap();
        b.activity.run_to(500_000_000);
        let due = b.activity.next_due();
        let mut d = b.rows[0].demand;
        d.policy = Policy::Functional;
        b.rows[0].change(d);
        assert_eq!(b.activity.next_due(), due);
        assert_eq!(b.rows[1].resolutions, 1);
        assert_eq!(b.rows[0].admitted.pixels, 0);
        b.activity.run_to(2_000_000_000);
        assert_eq!(
            b.activity.state_of(b.rows[0].node),
            b.activity.state_of(b.rows[1].node)
        );
    }
}
