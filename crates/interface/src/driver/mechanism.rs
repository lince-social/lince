mod controls;
mod view;

use crate::store::{self, ComponentKinds, Entry};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    vocab::{ItemId, Lod},
    world::{TimerId, World},
};
use lince_controls::look;
use lince_laboratory::mechanism::{
    Body, DT, Definition, Instance, Joint, JointKind, Motor, Point, STEP_NS,
};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

const KIND: &str = "laboratory.mechanism";
const KEY: &str = "mechanism.definition";
pub(crate) const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Mechanism editor",
    description: "Build and simulate bodies, joints and motors. Import or copy a reusable model.",
    size: [860., 650.],
    group: StoreGroup::Castles,
};

pub(crate) const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "mechanism.seeded",
    seed_ops: |_, _| Vec::new(),
};

pub(crate) fn place(w: &mut World, near: ItemId, model: &Definition) -> Result<(), String> {
    let text = model.encode()?;
    let mut next = store::native_item(&ENTRY);
    next.settings.push((KEY.into(), Value::Text(text.into())));
    if store::add_beside(w, next, near) {
        Ok(())
    } else {
        Err("Could not place this model in the current workspace.".into())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Motion,
    Bodies,
    Joints,
    Model,
}

struct Editor {
    item: ItemId,
    page: Signal<Page>,
    model: Signal<Rc<Definition>>,
    saved: Signal<Arc<str>>,
    notice: Signal<(Arc<str>, bool)>,
    selected: Signal<Option<u32>>,
    joint: Signal<Option<u32>>,
    frame: Signal<u64>,
    running: Signal<bool>,
    power: Signal<bool>,
    side: Signal<bool>,
    timer: Cell<Option<TimerId>>,
    simulation: RefCell<Option<Instance>>,
    previous: RefCell<Option<Rc<Definition>>>,
    import: RefCell<Arc<str>>,
    drafts: controls::Drafts,
}

fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let source = settings.iter().find_map(|(key, v)| match v {
        Value::Text(s) if key.as_ref() == KEY => Some(s.clone()),
        _ => None,
    });
    let opened = source.as_deref().map(Definition::parse).transpose();
    let error = opened.as_ref().err().cloned();
    let model = opened.ok().flatten().unwrap_or_default();
    let bytes = source.unwrap_or_else(|| model.encode().unwrap_or_default().into());
    let scope = w.kept_scope(item);
    let editor = w.within(scope, |w| {
        Rc::new(Editor {
            item,
            page: w.signal(if error.is_some() {
                Page::Model
            } else {
                Page::Motion
            }),
            selected: w.signal(model.bodies.last().map(|b| b.id)),
            joint: w.signal(model.joints.last().map(|j| j.id)),
            notice: w.signal((error.clone().unwrap_or_default().into(), error.is_some())),
            simulation: RefCell::new(None),
            timer: Cell::new(None),
            frame: w.signal(0),
            running: w.signal(false),
            power: w.signal(true),
            side: w.signal(false),
            previous: RefCell::new(None),
            drafts: controls::Drafts::default(),
            import: RefCell::new(if error.is_some() {
                bytes.clone()
            } else {
                Arc::from("")
            }),
            saved: w.signal(bytes),
            model: w.signal(Rc::new(model)),
        })
    });
    let saved = editor.saved;
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w, _| {
            w.peek(saved)
                .map(|text| vec![(KEY.into(), Value::Text(text))])
                .unwrap_or_default()
        }),
    );
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, parent| editor.build(w, parent)),
    );
    true
}

impl Editor {
    fn say(&self, w: &mut World, text: impl Into<Arc<str>>) {
        w.set(self.notice, (text.into(), false));
    }

    fn warn(&self, w: &mut World, why: String) {
        w.set(self.notice, (why.into(), true));
    }

    fn current(&self, w: &World) -> Rc<Definition> {
        w.peek(self.model).unwrap_or_default()
    }

    fn stop(&self, w: &mut World) {
        if let Some(sim) = self.simulation.borrow_mut().as_mut() {
            sim.release();
        }
        if let Some(id) = self.timer.take() {
            w.cancel_timer(id);
        }
        w.set(self.running, false);
    }

    fn reset(&self, w: &mut World) {
        self.stop(w);
        self.simulation.replace(None);
        w.set(self.power, true);
        self.refresh(w);
    }

    fn refresh(&self, w: &mut World) {
        let next = w.peek(self.frame).unwrap_or_default().wrapping_add(1);
        w.set(self.frame, next);
    }

    fn install(&self, w: &mut World, model: Definition) -> Result<(), String> {
        let encoded = model.encode()?;
        let old = self.current(w);
        self.drafts.reconcile(&old, &model);
        self.previous.replace(Some(old));
        self.reset(w);
        let selected = w.peek(self.selected).flatten();
        let joint = w.peek(self.joint).flatten();
        if !model.bodies.iter().any(|b| Some(b.id) == selected) {
            w.set(self.selected, model.bodies.last().map(|b| b.id));
        }
        if !model.joints.iter().any(|j| Some(j.id) == joint) {
            w.set(self.joint, model.joints.last().map(|j| j.id));
        }
        w.set(self.saved, encoded.into());
        w.set(self.model, Rc::new(model));
        Ok(())
    }

    fn edit(
        &self,
        w: &mut World,
        apply: impl FnOnce(&mut Definition) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut model = self.current(w).as_ref().clone();
        apply(&mut model)?;
        model.revision = model.revision.checked_add(1).ok_or("Revision exhausted.")?;
        self.install(w, model)
    }

    fn with_instance<T>(
        &self,
        w: &World,
        f: impl FnOnce(&mut Instance) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut sim = self.simulation.borrow_mut();
        if sim.is_none() {
            let m = self.current(w);
            if m.bodies.is_empty() {
                return Err("Add a body to start.".into());
            }
            *sim = Some(m.instantiate()?);
        }
        let instance = sim.as_mut().ok_or("No mechanism loaded.")?;
        instance.power(w.peek(self.power).unwrap_or(true));
        f(instance)
    }

    fn advance(&self, w: &mut World, steps: usize) -> Result<(), String> {
        self.with_instance(w, |s| {
            for _ in 0..steps {
                s.step()?;
            }
            Ok(())
        })?;
        self.refresh(w);
        Ok(())
    }

    fn schedule(self: &Rc<Self>, w: &mut World) {
        if self.timer.get().is_some() {
            return;
        }
        let e = self.clone();
        let id = w.after(STEP_NS * 4, move |w| {
            e.timer.take();
            if w.peek(e.running) != Some(true) {
                return;
            }
            if !w.items.get(&e.item).is_some_and(|i| i.demand == Lod::Live) || w.is_inert(e.item) {
                e.stop(w);
                return;
            }
            match e.advance(w, 4) {
                Ok(()) => e.schedule(w),
                Err(why) => {
                    e.stop(w);
                    e.warn(w, why);
                }
            }
        });
        self.timer.set(Some(id));
    }

    fn push(
        &self,
        w: &mut World,
        id: u32,
        impulse: Point,
        hit: Option<Point>,
    ) -> Result<(), String> {
        let m = self.current(w);
        let i = m
            .bodies
            .iter()
            .position(|b| b.id == id)
            .ok_or("Select a body first.")?;
        self.with_instance(w, |s| {
            let at = hit
                .or_else(|| s.state(i).map(|b| b.at))
                .ok_or("Unknown part.")?;
            s.push(i, impulse, at)
        })?;
        self.refresh(w);
        Ok(())
    }

    fn button(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        label: &str,
        action: impl Fn(&Rc<Self>, &mut World) -> Result<(), String> + 'static,
    ) -> NodeIdx {
        let e = self.clone();
        look::button(w, parent, label, move |w| {
            e.say(w, "");
            if let Err(why) = action(&e, w) {
                e.warn(w, why);
            }
        })
    }

    fn build(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        let frame = look::castle_frame(w, parent, "");
        let head = look::wrap_row(w, frame);
        let model = self.model;
        let title = w.bound_label(
            head,
            LayoutStyle::default().w(Sizing::Fill(1.)).min_w(176.),
            look::text(look::TITLE, look::INK),
            move |w| w.get(model).name.clone().into(),
        );
        w.rows.handlers.entry(title).or_default().drag = true;
        let page = self.page;
        for (label, target) in [
            ("Motion", Page::Motion),
            ("Bodies", Page::Bodies),
            ("Joints", Page::Joints),
            ("Model", Page::Model),
        ] {
            let tab = look::button(w, head, label, move |w| w.set(page, target));
            w.rows.handlers.entry(tab).or_default().keep_selection = true;
            look::bind_button_selection(w, tab, move |w| w.get(page) == target);
        }
        let notice = self.notice;
        let status = look::live_output(
            w,
            frame,
            "Mechanism notice",
            look::text(look::SMALL, look::MUTED),
            move |w| w.get(notice).0,
        );
        let item = self.item;
        w.effect(move |w| {
            let colour = if w.get(notice).1 {
                look::WARNING
            } else {
                look::MUTED
            };
            let scope = w.styles.scope_of(item);
            let style = w
                .styles
                .intern_text_in(scope, look::text(look::SMALL, colour));
            w.set_text_style(status, style);
        });
        let split = look::stack(w, frame);
        let left = look::form_body(w, split);
        let right = look::form_body(w, split);
        let diagram = w.layout_of(left).w(Sizing::Fixed(view::PANE_WIDTH));
        let controls = w.layout_of(right);
        look::split_view(w, split, (left, diagram), (right, controls), 734.);
        self.preview(w, left);
        let e = self.clone();
        w.effect(move |w| {
            let model = w.get(e.model);
            let page = w.get(e.page);
            let selected = matches!(page, Page::Motion | Page::Bodies)
                .then(|| w.get(e.selected))
                .flatten();
            let joint = (page == Page::Joints).then(|| w.get(e.joint)).flatten();
            w.untrack(|w| match page {
                Page::Motion => e.motion(w, right, &model, selected),
                Page::Bodies => e.bodies(w, right, &model, selected),
                Page::Joints => e.joints(w, right, &model, joint),
                Page::Model => e.portable(w, right, &model),
            });
        });
        let e = self.clone();
        w.on_cleanup(move |w| {
            if w.peek(e.running).is_some() {
                e.stop(w);
            }
        });
    }
}

pub(crate) fn arm(w: &mut World, item: ItemId, motor: Option<bool>) -> Result<(), String> {
    let limits = lince_scene::doc::relation::SHOULDER_LIMITS;
    let mass = super::rigid::arm_mass()?;
    let fixed =
        lince_dynamics::jointed::hinged_arms(1, &mass, Some([limits.lower, limits.upper]), [1, 2]);
    let mut m = Definition {
        name: "Jointed arm".into(),
        gravity_m_s2: fixed.gravity,
        ..Definition::default()
    };
    for b in fixed.bodies {
        let size = b.half.map(|x| x * 2.);
        let mut part = Body::block(b.source as u32, b.at, size);
        part.density_kg_m3 = b.mass.kilograms / size.into_iter().product::<f64>();
        part.name = b.name;
        part.fixed = b.mode == lince_dynamics::jointed::Mode::Fixed;
        part.friction = b.contact.friction;
        part.restitution = b.contact.restitution;
        m.bodies.push(part);
    }
    let h = &fixed.hinges[0];
    let mut j = Joint {
        id: 1,
        bodies: [1, 2],
        kind: JointKind::Revolute,
        pivot_m: [0.; 3],
        axis: h.axis,
        limits: h.limits,
        motor: None,
    };
    if let Some(locked) = motor {
        let winding = lince_network_solver::motor::Motor::default();
        m.name = "DC shaft · steady winding".into();
        m.gravity_m_s2 = [0.; 3];
        let load = &mut m.bodies[1];
        load.fixed = locked;
        load.name = "Rotor and load".into();
        load.centre_m = [0.; 3];
        load.size_m = [0.2, 0.2, 0.025];
        load.density_kg_m3 = (winding.rotor_kg_m2 + winding.load_kg_m2) / load.mass().inertia[2]
            * load.density_kg_m3;
        j.limits = None;
        j.motor = Some(Motor {
            volts: 6.,
            loop_ohms: 0.001,
            winding_ohms: winding.ohms,
            nm_a: winding.newton_metres_per_amp,
            ..Motor::default()
        });
    }
    m.joints.push(j);
    place(w, item, &m)
}
