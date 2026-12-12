//! Per-occurrence behavior policy and its Laboratory inspector on the native event kernel.
use super::spatial_sample::{Scene, cube, shade};
use lince_content::reactive::Signal;
use lince_content::{reactive::RtExt, rows::NodeIdx, style::LayoutStyle, world::World};
use lince_controls::look;
use lince_kernel::{Activity, NodeId, Quantity, Refusal, devices};
use lince_wire::scale::ScaleView;
use std::cell::Cell;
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
    fn picture(&self, consumer: bool) -> Arc<ScaleView> {
        let mut scene = Scene::default();
        for (i, r) in self
            .rows
            .iter()
            .enumerate()
            .take(if consumer { 1 } else { 2 })
        {
            let x = if i == 0 { -0.6 } else { 0.6 };
            let on = matches!(self.activity.state_of(r.node).first(), Some(lince_kernel::Value::Int(n)) if n % 2 != 0);
            scene.add(cube(), [x, 0., 0.05], [0.48, 0.48, 0.1], 0xff84796e);
            scene.add(cube(), [x, 0., 0.42], [0.06, 0.06, 0.7], 0xffbcc3ce);
            scene.add(
                shade(r.coarse_mesh),
                [x, 0., 0.96],
                [0.74, 0.74, 0.54],
                if on { 0xff76dcff } else { 0xff9c8b6b },
            );
        }
        if consumer {
            scene.view(CAMERA, [-0.05, 2.25, 1.35], [-0.6, 0., 0.65], 0.68)
        } else {
            scene.view([480, 240], [0., 2.75, 1.43], [0., 0., 0.65], 0.63)
        }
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
    let primary = w.scale_layer(parent, [480, 240]);
    w.update_scale_view(primary, bench.borrow().picture(false));
    let demand = w.signal(false);
    let revision = w.signal(0_u64);
    consumer(w, parent, bench.clone(), demand, revision);
    let row = look::wrap_row(w, parent);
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
            if matches!(index, 2 | 3) {
                w.update_scale_view(primary, b.picture(false));
                let next = w.get(revision).wrapping_add(1);
                w.set(revision, next);
            }
            w.set(demand, b.rows[0].admitted.pixels > 0);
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
const CAMERA: [u32; 2] = [320, 240];
const PERIOD_NS: u64 = 66_666_667;

/// Coalesce changes while a frame is pending. One consumer owns one slot
/// and one optional timer. The rate limit survives rapid close and reopen.
fn consumer(
    w: &mut World,
    parent: NodeIdx,
    bench: Rc<RefCell<Bench>>,
    demand: Signal<bool>,
    revision: Signal<u64>,
) {
    let earliest = Rc::new(Cell::new(0u64));
    look::keyed(
        w,
        parent,
        move |w| w.get(demand).then_some(()).into_iter().collect(),
        move |w, parent, _| {
            let layer = w.scale_layer(parent, CAMERA);
            let pending = Rc::new(Cell::new(None));
            let clean = pending.clone();
            w.on_cleanup(move |w| {
                if let Some(timer) = clean.take() {
                    w.cancel_timer(timer)
                }
            });
            let bench = bench.clone();
            let earliest = earliest.clone();
            w.effect(move |w| {
                w.get(revision);
                if pending.get().is_some() {
                    return;
                }
                let wait = earliest.get().saturating_sub(lince_wire::now_ns());
                let (bench, earliest, done) = (bench.clone(), earliest.clone(), pending.clone());
                let draw = move |w: &mut World| {
                    done.set(None);
                    if w.peek(demand) != Some(true) {
                        return;
                    }
                    w.update_scale_view(layer, bench.borrow().picture(true));
                    earliest.set(lince_wire::now_ns().saturating_add(PERIOD_NS));
                };
                if wait == 0 {
                    draw(w)
                } else {
                    pending.set(Some(w.after(wait, draw)))
                }
            });
            layer
        },
    );
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coarse_shade_changes_only_lamp_a_geometry_and_keeps_the_timer_due() {
        let mut b = Bench::new().unwrap();
        b.activity.run_to(500_000_000);
        let due = b.activity.next_due();
        let full = b.picture(false);
        b.rows[0].coarse_mesh = true;
        let reduced = b.picture(false);
        let triangles = |v: &ScaleView, index| {
            v.instances
                .iter()
                .find(|i| i.index == index)
                .unwrap()
                .mesh
                .indices
                .len()
                / 3
        };
        assert_eq!(triangles(&full, 2), 48 * 4);
        assert_eq!(triangles(&reduced, 2), 6 * 4);
        for original in full.instances.iter().filter(|p| p.index != 2) {
            assert!(reduced.instances.contains(original));
        }
        assert_eq!(b.activity.next_due(), due);
        assert_eq!(b.rows[0].resolutions, 1);
        assert_eq!(b.rows[1].resolutions, 1);
        b.activity.run_to(1_000_000_000);
        assert_eq!(
            b.activity.state_of(b.rows[0].node),
            b.activity.state_of(b.rows[1].node)
        );
    }

    #[test]
    fn consumer_submits_only_with_demand_and_releases_its_camera() {
        use lince_content::harness::{StageDouble, headless_content};
        use lince_wire::ShellRequest;
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(content, block, [800., 600.]);
        let signals = Rc::new(Cell::new(None));
        let control = signals.clone();
        d.w().add_item(
            1,
            "Lamp",
            Rc::new(move |w, _, root| {
                let demand = w.signal(false);
                let revision = w.signal(0);
                control.set(Some((demand, revision)));
                consumer(
                    w,
                    root,
                    Rc::new(RefCell::new(Bench::new().unwrap())),
                    demand,
                    revision,
                );
            }),
        );
        d.place(1, [0., 0.], [320., 240.], lince_wire::Lod::Live);
        d.pump();
        let (demand, revision) = signals.get().unwrap();
        let draws = |d: &StageDouble| {
            d.shell
                .iter()
                .filter_map(|r| match r {
                    ShellRequest::ScaleView { view, .. } => Some(view.size),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert!(draws(&d).is_empty());
        d.w().set(demand, true);
        d.pump();
        assert_eq!(draws(&d), [CAMERA]);
        assert_eq!(CAMERA, [320, 240]);
        assert!(PERIOD_NS * 15 >= 1_000_000_000);
        d.w().set(demand, false);
        d.pump();
        d.w().set(revision, 1);
        d.pump();
        assert_eq!(draws(&d), [CAMERA]);
        assert_eq!(d.pump(), 0);
    }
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
