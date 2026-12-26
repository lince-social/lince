use super::*;
use lince_content::{
    image::ImageFit,
    rows::{Role, Semantics, ValueHandler, ValueSpec},
    style::Visual,
};
use lince_scene::doc::{NO_ROTATION, rotate};
use lince_wire::ValuePhase;

const WIDTH: usize = 384;
const HEIGHT: usize = 288;
type Screen = [f64; 2];
type Colour = [u8; 4];

#[derive(Clone, Copy)]
struct Camera {
    centre: Screen,
    scale: f64,
    horizontal: usize,
}

impl Camera {
    fn fit(m: &Definition, side: bool) -> Self {
        let horizontal = if side { 2 } else { 0 };
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for b in &m.bodies {
            for (i, k) in [horizontal, 1].into_iter().enumerate() {
                min[i] = min[i].min(b.centre_m[k] - b.size_m[k] / 2.);
                max[i] = max[i].max(b.centre_m[k] + b.size_m[k] / 2.);
            }
        }
        if m.bodies.is_empty() {
            min = [-0.5; 2];
            max = [0.5; 2];
        }
        Self {
            horizontal,
            centre: [(min[0] + max[0]) / 2., (min[1] + max[1]) / 2.],
            scale: (WIDTH as f64 / (max[0] - min[0])).min(HEIGHT as f64 / (max[1] - min[1])) * 0.76,
        }
    }

    fn screen(self, p: Point) -> Screen {
        [
            WIDTH as f64 / 2. + (p[self.horizontal] - self.centre[0]) * self.scale,
            HEIGHT as f64 / 2. - (p[1] - self.centre[1]) * self.scale,
        ]
    }

    fn world(self, p: [f32; 2]) -> Point {
        let mut point = [0.; 3];
        point[self.horizontal] =
            self.centre[0] + (f64::from(p[0]) - 0.5) * WIDTH as f64 / self.scale;
        point[1] = self.centre[1] - (f64::from(p[1]) - 0.5) * HEIGHT as f64 / self.scale;
        point
    }
}

struct Canvas(Vec<u8>);
impl Canvas {
    fn dot(&mut self, p: Screen, radius: i32, colour: Colour) {
        let [cx, cy] = p.map(|x| x.round().clamp(-10000., 10000.) as i32);
        for y in (cy - radius).max(0)..=(cy + radius).min(HEIGHT as i32 - 1) {
            for x in (cx - radius).max(0)..=(cx + radius).min(WIDTH as i32 - 1) {
                if (x - cx).pow(2) + (y - cy).pow(2) <= radius * radius {
                    let n = (y as usize * WIDTH + x as usize) * 4;
                    self.0[n..n + 4].copy_from_slice(&colour);
                }
            }
        }
    }

    fn line(&mut self, a: Screen, b: Screen, r: i32, c: Colour) {
        let n = (a[0] - b[0])
            .abs()
            .max((a[1] - b[1]).abs())
            .ceil()
            .clamp(1., 1024.) as usize;
        for i in 0..=n {
            self.dot(
                std::array::from_fn(|k| a[k] + (b[k] - a[k]) * i as f64 / n as f64),
                r,
                c,
            );
        }
    }
}

fn pose(sim: Option<&Instance>, i: usize, b: &Body) -> (Point, [f64; 4]) {
    sim.and_then(|s| s.state(i))
        .map_or((b.centre_m, NO_ROTATION), |p| (p.at, p.rotation))
}

fn draw(
    m: &Definition,
    sim: Option<&Instance>,
    camera: Camera,
    active: Option<u32>,
    colours: [Colour; 5],
) -> Vec<u8> {
    let [surface, divider, ink, accent, muted] = colours;
    let mut canvas = Canvas(surface.repeat(WIDTH * HEIGHT));
    for x in (0..WIDTH).step_by(24) {
        for y in (0..HEIGHT).step_by(24) {
            canvas.dot([x as f64, y as f64], 1, divider);
        }
    }
    for (i, b) in m.bodies.iter().enumerate() {
        let (at, q) = pose(sim, i, b);
        let chosen = active == Some(b.id);
        let colour = if chosen {
            accent
        } else if b.fixed {
            muted
        } else {
            ink
        };
        let corners: [Screen; 8] = std::array::from_fn(|k| {
            let r = rotate(
                q,
                std::array::from_fn(|d| b.size_m[d] * if k & (1 << d) == 0 { -0.5 } else { 0.5 }),
            );
            camera.screen(std::array::from_fn(|d| at[d] + r[d]))
        });
        for k in 0..8 {
            for bit in [1, 2, 4] {
                if k & bit == 0 {
                    canvas.line(corners[k], corners[k | bit], i32::from(chosen), colour);
                }
            }
        }
        let centre = camera.screen(at);
        canvas.dot(centre, 3, colour);
        if b.fixed {
            for dy in [-5., 5.] {
                canvas.line(
                    [centre[0] - 5., centre[1] - dy],
                    [centre[0] + 5., centre[1] + dy],
                    1,
                    colour,
                );
            }
        }
    }
    for j in &m.joints {
        for id in j.bodies {
            let Some((i, b)) = m.bodies.iter().enumerate().find(|(_, b)| b.id == id) else {
                continue;
            };
            let (at, q) = pose(sim, i, b);
            let offset = rotate(q, std::array::from_fn(|k| j.pivot_m[k] - b.centre_m[k]));
            let point = camera.screen(std::array::from_fn(|k| at[k] + offset[k]));
            canvas.line(camera.screen(at), point, 0, muted);
            canvas.dot(point, 5, ink);
            canvas.dot(point, 3, if j.motor.is_some() { accent } else { surface });
        }
    }
    canvas.0
}

impl Editor {
    pub(super) fn preview(self: &Rc<Self>, w: &mut World, root: NodeIdx) {
        let m = self.model;
        look::live_output(
            w,
            root,
            "Model revision",
            look::text(look::BODY, look::INK),
            move |w| {
                let m = w.get(m);
                format!(
                    "Revision {} · {} bodies · {} joints",
                    m.revision,
                    m.bodies.len(),
                    m.joints.len()
                )
                .into()
            },
        );
        let size = [WIDTH as u32, HEIGHT as u32];
        let key = w.image_canvas(size);
        let image = w.image(
            root,
            LayoutStyle::default().fixed(WIDTH as f32, HEIGHT as f32),
            Visual::NONE,
            key,
            ImageFit::Fill,
        );
        w.semantics(
            image,
            Semantics {
                role: Role::Image,
                name: Some("Mechanism view".into()),
                ..Default::default()
            },
        );
        let e = self.clone();
        w.effect(move |w| {
            let width = (w.item_size(e.item)[0] - 40.).clamp(160., WIDTH as f32);
            w.set_layout(
                image,
                LayoutStyle::default().fixed(width, width * HEIGHT as f32 / WIDTH as f32),
            );
        });
        let e = self.clone();
        w.effect(move |w| {
            let model = w.get(e.model);
            let _ = w.get(e.frame);
            let selected = w.get(e.selected);
            let camera = Camera::fit(&model, w.get(e.side));
            w.track_theme();
            let theme = w.theme_of(e.item);
            let colours = [
                look::PANEL,
                look::DIVIDER,
                look::INK,
                look::ACCENT,
                look::MUTED,
            ]
            .map(|c| theme.colour(c).to_le_bytes());
            let pixels = draw(
                &model,
                e.simulation.borrow().as_ref(),
                camera,
                selected,
                colours,
            );
            w.set_image_pixels(key, size, pixels.into());
        });
        let start = Cell::new(None);
        let e = self.clone();
        let drag: ValueHandler = Rc::new(move |w, _, at, phase| {
            let m = e.current(w);
            let camera = Camera::fit(&m, w.peek(e.side).unwrap_or_default());
            let mut point = camera.world(at);
            match phase {
                ValuePhase::Begin => {
                    start.take();
                    let sim = e.simulation.borrow();
                    let hit = m.bodies.iter().enumerate().rev().find_map(|(i, b)| {
                        let (p, q) = pose(sim.as_ref(), i, b);
                        let horiz = camera.horizontal;
                        let depth = 2 - horiz;
                        point[depth] = p[depth];
                        let inv = [-q[0], -q[1], -q[2], q[3]];
                        let local = rotate(inv, std::array::from_fn(|k| point[k] - p[k]));
                        (0..3)
                            .all(|k| local[k].abs() <= b.size_m[k] / 2. + 5. / camera.scale)
                            .then_some((b.id, point))
                    });
                    drop(sim);
                    if let Some((id, hit)) = hit {
                        e.stop(w);
                        w.set(e.selected, Some(id));
                        start.set(Some((id, hit, m.revision)));
                    }
                }
                ValuePhase::Move => {}
                ValuePhase::End => {
                    let Some((id, hit, revision)) = start.take() else {
                        return;
                    };
                    if revision != m.revision {
                        return;
                    }
                    point[2 - camera.horizontal] = hit[2 - camera.horizontal];
                    let distance = std::array::from_fn::<_, 3, _>(|k| point[k] - hit[k]);
                    if distance.iter().all(|x| x.abs() * camera.scale < 3.) {
                        return;
                    }
                    let Some(b) = m.bodies.iter().find(|b| b.id == id) else {
                        return;
                    };
                    let impulse = distance.map(|x| x * b.mass().kilograms * 2.);
                    match e.push(w, id, impulse, Some(hit)) {
                        Ok(()) => {
                            e.say(w, "Push applied from the release gesture.");
                            w.set(e.running, true);
                            e.schedule(w);
                        }
                        Err(error) => e.say(w, error),
                    }
                }
            }
        });
        w.rows.handlers.entry(image).or_default().value = Some((
            ValueSpec {
                axes: [true, true],
                ..Default::default()
            },
            drag,
        ));
        w.hit_dirty.insert(self.item);
        let row = look::wrap_row(w, root);
        let start = self.button(w, row, "Play", |e, w| {
            e.with_instance(w, |_| Ok(()))?;
            w.set(e.running, true);
            e.schedule(w);
            Ok(())
        });
        let running = self.running;
        look::bind_action_style(w, start, look::ActionStyle::Primary, move |w| {
            w.get(running) || w.get(m).bodies.is_empty()
        });
        let pause = self.button(w, row, "Pause", |e, w| {
            e.stop(w);
            Ok(())
        });
        look::bind_action_style(w, pause, look::ActionStyle::Normal, move |w| {
            !w.get(running)
        });
        let step = self.button(w, row, "Step", |e, w| {
            e.stop(w);
            e.advance(w, 1)
        });
        look::bind_action_style(w, step, look::ActionStyle::Normal, move |w| {
            w.get(m).bodies.is_empty()
        });
        self.button(w, row, "Reset", |e, w| {
            e.reset(w);
            Ok(())
        });
        look::toggle_button(w, row, self.side, "Projection", "Front · XY", "Side · ZY");
        let e = self.clone();
        let readout=w.bound_label(root, LayoutStyle::default().w(Sizing::Fill(1.)),look::text(look::BODY,look::INK),move |w| {
            let model=w.get(e.model);
            let selected=w.get(e.selected);
            let _=w.get(e.frame);
            let playing=w.get(e.running);
            let sim=e.simulation.borrow();
            let seconds=sim.as_ref().map_or(0., |s| s.tick() as f64*DT);
            let mut text=format!("{} · {seconds:.3} s",if playing {"Playing"} else {"Paused"});
            if let Some((i,b))=model.bodies.iter().enumerate().find(|(_,b)| Some(b.id)==selected) {
                let ([x,y,z],_)=pose(sim.as_ref(),i,b);
                text+=&format!("\n#{} {} · {:.4} kg{}\nPosition ({x:.4}, {y:.4}, {z:.4}) m",b.id,b.name,b.mass().kilograms,if b.fixed {" · fixed"} else {""});
                if let Some(state)=sim.as_ref().and_then(|s| s.state(i)) {
                    let [vx,vy,vz]=state.velocity;
                    text+=&format!("\nVelocity ({vx:.3}, {vy:.3}, {vz:.3}) m/s");
                }
            }
            for (i,j) in model.joints.iter().enumerate() {
                if let Some((r,k))=sim.as_ref().and_then(|s| s.drive(i)) {
                    text+=&format!("\nJoint #{} · {:.3} A · {:.4} N·m · {:.3} rad/s\nBack-EMF {:.3} V · {:.3} W heat · {:.3} K",j.id,r.amps,r.torque_nm,r.radians_per_s,r.back_emf_v,r.winding_watts,k);
                }
            }
            text.into()
        });
        w.semantics(
            readout,
            Semantics {
                role: Role::Label,
                name: Some("Motion readings".into()),
                ..Default::default()
            },
        );
        look::copyable_output(w, readout);
        let e = self.clone();
        w.effect(move |w| {
            let _ = w.get(e.model);
            if e.previous.borrow().is_some() {
                w.untrack(|w| {
                    e.button(w, root, "Undo model edit", |e, w| {
                        let old = e.previous.borrow().clone().ok_or("No previous model.")?;
                        e.install(w, (*old).clone())?;
                        e.previous.take();
                        Ok(())
                    });
                });
            }
        });
    }
}
