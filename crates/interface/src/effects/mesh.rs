//! Mesh effects as geometry (the old `shader_effects/mesh.rs` and `description/shader/spatial*`;
//! stage DR-104): an effect's shape — sphere, plane or cuboid —, triangles its
//! `generate_vertex` makes, its `deform_vertex`, and its colour at each vertex.
//!
//! The geometry is made on the CPU by `lince_world::effect::mesh::build`, on a worker
//! (`World::job`), from the product's texts as they are. It is shown two ways:
//!
//! - **As a picture in an item** ([`preview`], and over its item on a flat canvas, [`flat`]):
//!   the mesh drawn here in its colour stage's colours (a plain mesh lit from the upper left),
//!   into an image Content shows like any other, with "Rotate 3D preview" under it (an eighth of
//!   a turn about the vertical axis a press). A `wgsl` fence of a description whose text is a mesh
//!   program shows it (`effect_preview::install`). One picture per text and per turn: a
//!   deformation that reads the time is drawn at time 0 there; over its item on a flat canvas
//!   the picture moves with the time while it shows ([`flat`]'s `Moving`).
//! - **As the item's body in a 3D view** ([`Bodies`]): the Stage puts the mesh in the place of
//!   the box behind the item's face (`Stage::set_effect_mesh`), where the World's passes light it
//!   and let it cast and take shadows like any body; an effect whose colour is a function of the
//!   texture coordinates still goes onto the item's material (`Stage::show_effect_on_material`).
//! - **Moving with the time on the GPU** (stage DR-117; the gate `mesh-motion`): a mesh whose
//!   stages read the time, with motion allowed, is built once; its body carries the recipe the
//!   Stage draws its vertices again from each frame that shows it ([`Plan::body_recipe`]), and its
//!   picture on a flat canvas is the Stage's effect image of its picture recipe
//!   ([`Plan::picture_recipe`], [`flat`]). Nothing of it runs on the CPU per frame. Stages the GPU
//!   cannot run (a loop, two texts naming one thing) keep the CPU's picture and a still body.
//!
//! **Gated.** All of it runs only behind the gate of unvalidated GPU paths
//! (`lince_wire::unvalidated`, path `mesh-effect`): the picture is CPU work and an image upload,
//! the body is new vertex data through the World's mesh arena, and none of it was ever compiled
//! or run. With the gate closed a mesh effect shows flat on its item or on its material, and a
//! mesh fence shows its source, as before.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::image::{ImageFit, ImageKey};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;
use lince_world::effect::mesh::{self as geometry, Geometry, Recipe, Shape};
use nucleus::shader_effect::spatial::MeshSettings;

use super::{INPUTS_STRUCT, Inputs};

mod flat;

/// The declarations a stage's text is followed by, each left out of a text that makes its own.
const PRELUDE: &[(&str, &str)] = &[
    ("struct ShaderInputs", INPUTS_STRUCT),
    (
        "struct MeshVertex",
        "struct MeshVertex { position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> };",
    ),
    (
        "struct MeshPoint",
        "struct MeshPoint { local_position: vec3<f32>, world_position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> };",
    ),
];

/// The vertices a fence's `generate_vertex` is asked for (a fence carries no settings; the
/// product's control offers 6, 96, 768, 3,072 and 4,095).
pub const FENCE_VERTICES: u32 = 768;
/// The displacement limit of a fence's `deform_vertex` (the product's default).
pub const FENCE_DISPLACEMENT: f32 = 0.25;
/// The largest picture drawn, px.
pub const PICTURE_MAX: [u32; 2] = [512, 320];
/// Pixels of triangle bounding boxes one picture may walk.
const PICTURE_WORK: u64 = 24_000_000;
/// The old preview's camera (`description/shader/spatial.rs` at 51684cbe): where it looks from
/// before any press, at [`EYE_DISTANCE`] times the mesh's extent, with Bevy's default perspective
/// (a vertical field of view of 45°) over the picture's height.
const EYE: [f32; 3] = [1.4, 0.9, 1.7];
const EYE_DISTANCE: f32 = 5.0;
const FOV_Y: f32 = std::f32::consts::FRAC_PI_4;

/// The picture's camera for a mesh of `extent`, `turns` eighths of a turn about the vertical axis
/// (each press of "Rotate 3D preview" turns the camera's place a quarter of π, as the old did), for
/// a picture `aspect` wide to high: its eye and its focal lengths across and down.
pub fn camera(extent: f32, turns: u32, aspect: f32) -> ([f32; 3], [f32; 2]) {
    let l = (EYE[0] * EYE[0] + EYE[1] * EYE[1] + EYE[2] * EYE[2]).sqrt();
    let d = EYE_DISTANCE
        * if extent.is_finite() {
            extent.clamp(0.5, 1.0)
        } else {
            0.5
        }
        / l;
    let a = (turns % 8) as f32 * std::f32::consts::FRAC_PI_4;
    let (sa, ca) = (a.sin(), a.cos());
    let eye = [
        (EYE[0] * ca + EYE[2] * sa) * d,
        EYE[1] * d,
        (-EYE[0] * sa + EYE[2] * ca) * d,
    ];
    let fy = 1.0 / (FOV_Y * 0.5).tan();
    (eye, [fy / aspect.max(1.0e-3), fy])
}
/// The colour of a mesh with no colour stage.
const PLAIN: [f32; 3] = [0.62, 0.66, 0.72];

/// Whether mesh effects are made into geometry in this process.
pub fn shown() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::MESH_EFFECT)
}

/// The product's shape as the engine's.
pub fn shape(s: nucleus::shader_effect::spatial::Shape) -> Shape {
    match s {
        nucleus::shader_effect::spatial::Shape::Sphere => Shape::Sphere,
        nucleus::shader_effect::spatial::Shape::Plane => Shape::Plane,
        nucleus::shader_effect::spatial::Shape::Cuboid => Shape::Cuboid,
    }
}

/// What a mesh is built from, owned: it crosses to the worker.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub shape: Shape,
    pub generate: Option<(Arc<str>, u32)>,
    pub deform: Option<(Arc<str>, f32)>,
    pub shade: Option<Arc<str>>,
    pub inputs: Inputs,
}

impl Plan {
    /// A fence's text: a sphere, with the stages the text defines.
    pub fn of_text(text: &Arc<str>, inputs: Inputs) -> Plan {
        Plan {
            shape: Shape::Sphere,
            generate: text
                .contains("fn generate_vertex(")
                .then(|| (text.clone(), FENCE_VERTICES)),
            deform: text
                .contains("fn deform_vertex(")
                .then(|| (text.clone(), FENCE_DISPLACEMENT)),
            shade: (text.contains("fn shade_mesh(") || text.contains("fn shade("))
                .then(|| text.clone()),
            inputs,
        }
    }

    /// A Record's mesh effect: its settings and its selected program's text.
    pub fn of_effect(settings: &MeshSettings, program: &Arc<str>, inputs: Inputs) -> Plan {
        Plan {
            shape: shape(settings.shape),
            generate: settings
                .geometry
                .as_ref()
                .map(|g| (Arc::from(g.source.as_str()), g.vertices)),
            deform: settings
                .deformation
                .as_ref()
                .map(|d| (Arc::from(d.source.as_str()), d.max_displacement)),
            shade: Some(program.clone()),
            inputs,
        }
    }

    /// The mesh, or the stages' findings as one text. Runs on a worker: bounded by the engine's
    /// fuel, never by the text.
    pub fn build(&self) -> Result<Geometry, String> {
        geometry::build(&self.recipe(), &self.inputs(0.0)).map_err(|found| findings(&found))
    }

    /// The mesh made ready to be built again at other times ([`geometry::Prepared`]): its stages
    /// parsed, its triangles made where they do not move. On a worker.
    pub fn prepare(&self) -> Result<geometry::Prepared, String> {
        geometry::Prepared::new(&self.recipe(), &self.inputs(0.0)).map_err(|found| findings(&found))
    }

    /// The recipe the GPU draws this mesh's picture from at any time (stage DR-117), where a
    /// moving mesh is drawn again by the GPU (the gate `mesh-motion`), it moves, and its stages
    /// make a program the GPU runs (checked here, on a worker); `None` otherwise (its picture is
    /// drawn on the CPU, [`flat`]'s `Moving`). The picture is the CPU's ([`picture_rgba`]): the
    /// old preview's [`camera`] over the item's box.
    pub fn picture_recipe(&self) -> Option<Arc<str>> {
        let size = self.inputs.size.map(|s| {
            if s.is_finite() {
                s.round().max(0.0)
            } else {
                0.0
            }
        });
        if size[0] < 1.0 || size[1] < 1.0 {
            return None;
        }
        let (eye, focal) = camera(geometry::gpu::extent(&self.recipe()), 0, size[0] / size[1]);
        self.gpu_recipe(geometry::gpu::Target::Picture { eye, focal })
    }

    /// The recipe of this mesh's body in 3D, drawn again by the GPU each frame that shows it
    /// (stage DR-117), on the same terms as [`Plan::picture_recipe`].
    pub fn body_recipe(&self) -> Option<Arc<str>> {
        self.gpu_recipe(geometry::gpu::Target::Body)
    }

    fn gpu_recipe(&self, target: geometry::gpu::Target) -> Option<Arc<str>> {
        if self.inputs.still
            || !lince_wire::unvalidated::allows(lince_wire::unvalidated::path::MESH_MOTION)
        {
            return None;
        }
        let text = geometry::gpu::recipe(&self.recipe(), &self.inputs(0.0), target);
        let program = geometry::gpu::program(&text).ok()?;
        program.uses_time.then(|| Arc::from(text))
    }

    fn recipe(&self) -> Recipe<'_> {
        Recipe {
            shape: self.shape,
            generate: self.generate.as_ref().map(|(t, n)| (t.as_ref(), *n)),
            deform: self.deform.as_ref().map(|(t, d)| (t.as_ref(), *d)),
            shade: self.shade.as_deref(),
            prelude: PRELUDE,
        }
    }

    /// The stages' inputs at `time` (seconds).
    pub fn inputs(&self, time: f32) -> geometry::Inputs {
        geometry::Inputs {
            size: self.inputs.size,
            time,
            quantity: self.inputs.quantity,
            numeric: self.inputs.numeric,
            numeric_present: self.inputs.numeric_present,
            task_state: self.inputs.mapped.task as u32,
            progress: self.inputs.mapped.progress,
            motion: !self.inputs.still,
        }
    }
}

/// The stages' findings as one text: the first eight, each with its line.
fn findings(found: &[lince_world::effect::Diagnostic]) -> String {
    found
        .iter()
        .take(8)
        .map(|d| match d.line {
            Some(line) => format!("Line {line}: {}", d.message),
            None => d.message.clone(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Hands mesh effects' geometry to the Stage thread, by item (`None`: the box again): found in
/// the World (`World::set_ext`), installed by the Program over `Adder::bodies`.
pub struct ToStage(pub Rc<dyn Fn(Vec<(ItemId, Option<Arc<Geometry>>)>)>);

/// The most items given a body at once.
pub const BODIES_MOST: usize = 64;

/// The bodies of the items that show a Record's mesh effect: the plan each wants, gathered while
/// the effects are matched (`super::wanted`), and the plan each was last built from. A plan that
/// changed is built again on a worker and handed to the Stage when it lands; an item that no
/// longer wants one gets its box back. Nothing here runs per frame.
#[derive(Default)]
pub struct Bodies {
    wanted: RefCell<HashMap<ItemId, Plan>>,
    built: RefCell<HashMap<ItemId, Plan>>,
    ready: RefCell<HashMap<ItemId, Arc<Geometry>>>,
    /// The same meshes as pictures in their items on a flat canvas ([`flat`]).
    pictures: Rc<flat::Pictures>,
}

impl super::Installed {
    /// Geometry from this item's current completed mesh plan, with the identity of its source.
    pub(crate) fn projection_mesh(&self, item: ItemId) -> Option<((u64, u64), Arc<Geometry>)> {
        if !shown() {
            return None;
        }
        let shown = self.shown.borrow();
        let report = shown
            .get(&item)
            .filter(|want| want.2)
            .map(|want| want.1)
            .or_else(|| self.floating.mesh_report(item))?;
        Some((report, self.bodies.ready.borrow().get(&item)?.clone()))
    }
}

impl Bodies {
    /// A matching starts: no item wants a body yet.
    pub(super) fn begin(&self) {
        self.wanted.borrow_mut().clear();
    }

    /// `item` shows a mesh effect built from `plan`. Past [`BODIES_MOST`] items the rest keep
    /// their boxes.
    pub(super) fn want(&self, item: ItemId, plan: Plan) {
        let mut wanted = self.wanted.borrow_mut();
        if shown() && (wanted.len() < BODIES_MOST || wanted.contains_key(&item)) {
            wanted.insert(item, plan);
        }
    }

    /// The matching ended: what changed is built and handed on.
    pub(super) fn sync(&self, w: &mut World) {
        if !shown() {
            return;
        }
        let Some(to_stage) = w.ext::<ToStage>() else {
            return;
        };
        let mut jobs: Vec<(ItemId, Plan)> = Vec::new();
        {
            let wanted = self.wanted.borrow();
            let mut built = self.built.borrow_mut();
            let gone: Vec<(ItemId, Option<Arc<Geometry>>)> = built
                .keys()
                .filter(|item| !wanted.contains_key(*item))
                .map(|item| (*item, None))
                .collect();
            for (item, _) in &gone {
                built.remove(item);
                self.ready.borrow_mut().remove(item);
            }
            if !gone.is_empty() {
                self.pictures
                    .gone(w, &gone.iter().map(|(item, _)| *item).collect::<Vec<_>>());
                (to_stage.0)(gone);
            }
            for (item, plan) in wanted.iter() {
                if built.get(item) != Some(plan) {
                    if self.ready.borrow_mut().remove(item).is_some() {
                        (to_stage.0)(vec![(*item, None)]);
                    }
                    built.insert(*item, plan.clone());
                    jobs.push((*item, plan.clone()));
                }
            }
        }
        for (item, plan) in jobs {
            let (work, landed, to_stage) = (plan.clone(), plan, to_stage.clone());
            w.job(
                move || {
                    work.build().ok().map(|g| {
                        Arc::new(Geometry {
                            motion: work.body_recipe(),
                            ..g
                        })
                    })
                },
                move |w: &mut World, g: Option<Arc<Geometry>>| {
                    if let Some(e) = w.ext::<super::Installed>()
                        && e.bodies.built.borrow().get(&item) == Some(&landed)
                    {
                        if let Some(geometry) = &g {
                            e.bodies.ready.borrow_mut().insert(item, geometry.clone());
                            if e.floating.mesh_report(item).is_none() {
                                e.bodies.pictures.landed(w, item, geometry.clone(), &landed);
                            }
                        }
                        (to_stage.0)(vec![(item, g)]);
                    }
                },
            );
        }
    }
}

/// `g` drawn into a PNG of `size` px (within [`PICTURE_MAX`]), the camera `turns` eighths of a
/// turn about the vertical axis: every triangle, nearest first by a depth buffer, each vertex in
/// its colour stage's colour (a mesh without one in a plain colour lit by its normal). Bounded by the picture's size and [`PICTURE_WORK`].
pub fn picture(g: &Geometry, size: [u32; 2], turns: u32) -> Result<Arc<[u8]>, String> {
    let image = picture_rgba(g, size, turns)?;
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(png.into_inner().into())
}

pub(crate) fn picture_rgba(
    g: &Geometry,
    size: [u32; 2],
    turns: u32,
) -> Result<image::RgbaImage, String> {
    let (bw, bh) = (size[0].max(1) as f32, size[1].max(1) as f32);
    let fit = (PICTURE_MAX[0] as f32 / bw)
        .min(PICTURE_MAX[1] as f32 / bh)
        .min(1.0);
    let (width, height) = (
        ((bw * fit).round() as u32).clamp(16, PICTURE_MAX[0]),
        ((bh * fit).round() as u32).clamp(16, PICTURE_MAX[1]),
    );
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or("The picture is too large")?;
    let bytes = pixels.checked_mul(4).ok_or("The picture is too large")?;
    let mut rgba = vec![0u8; bytes];
    let mut depth = vec![f32::NEG_INFINITY; pixels];
    let (eye, focal) = camera(g.extent, turns, width as f32 / height as f32);
    let [r, u, f] = geometry::gpu::look(eye);
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let light = {
        let l = [-0.35f32, 0.50, 0.79];
        let len = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
        [l[0] / len, l[1] / len, l[2] / len]
    };
    let placed: Vec<([f32; 3], [f32; 3])> = g
        .vertices
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let d = [
                v.position[0] - eye[0],
                v.position[1] - eye[1],
                v.position[2] - eye[2],
            ];
            let z = dot(d, f);
            let n = [dot(v.normal, r), dot(v.normal, u), -dot(v.normal, f)];
            let lit = 0.24
                + 0.76
                    * (n[0] * light[0] + n[1] * light[1] + n[2] * light[2])
                        .abs()
                        .min(1.0);
            let c = g
                .colours
                .get(i)
                .map_or([PLAIN[0] * lit, PLAIN[1] * lit, PLAIN[2] * lit], |c| {
                    [c[0], c[1], c[2]].map(lince_world::math::linear_to_srgb)
                });
            if z < geometry::gpu::NEAR {
                return ([f32::NAN; 3], c);
            }
            let (x, y) = (dot(d, r) * focal[0] / z, dot(d, u) * focal[1] / z);
            (
                [
                    width as f32 * 0.5 * (1.0 + x),
                    height as f32 * 0.5 * (1.0 - y),
                    1.0 / z,
                ],
                c,
            )
        })
        .collect();
    let edge = |a: [f32; 3], b: [f32; 3], x: f32, y: f32| {
        (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
    };
    let mut work = 0u64;
    for t in g.indices.chunks_exact(3) {
        let (Some((a, ca)), Some((b, cb)), Some((c, cc))) = (
            placed.get(t[0] as usize),
            placed.get(t[1] as usize),
            placed.get(t[2] as usize),
        ) else {
            continue;
        };
        let (a, b, c) = (*a, *b, *c);
        if ![a, b, c].iter().all(|p| p.iter().all(|x| x.is_finite())) {
            continue;
        }
        let area = edge(a, b, c[0], c[1]);
        if area.abs() < 0.01 {
            continue;
        }
        let x0 = a[0].min(b[0]).min(c[0]).floor().clamp(0.0, width as f32) as u32;
        let x1 = a[0].max(b[0]).max(c[0]).ceil().clamp(0.0, width as f32) as u32;
        let y0 = a[1].min(b[1]).min(c[1]).floor().clamp(0.0, height as f32) as u32;
        let y1 = a[1].max(b[1]).max(c[1]).ceil().clamp(0.0, height as f32) as u32;
        work = work
            .saturating_add(u64::from(x1.saturating_sub(x0)) * u64::from(y1.saturating_sub(y0)));
        if work > PICTURE_WORK {
            return Err("Too much overlapping geometry for a preview".into());
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let u = edge(b, c, px, py) / area;
                let v = edge(c, a, px, py) / area;
                let w = 1.0 - u - v;
                if u.min(v).min(w) < 0.0 {
                    continue;
                }
                let z = a[2] * u + b[2] * v + c[2] * w;
                let k = y as usize * width as usize + x as usize;
                let Some(nearest) = depth.get_mut(k) else {
                    continue;
                };
                if z > *nearest {
                    *nearest = z;
                    let Some(out) = rgba.get_mut(k * 4..k * 4 + 4) else {
                        continue;
                    };
                    let (wa, wb, wc) = (a[2] * u / z, b[2] * v / z, c[2] * w / z);
                    for (o, i) in out.iter_mut().zip(0..3usize) {
                        *o = ((ca[i] * wa + cb[i] * wb + cc[i] * wc).clamp(0.0, 1.0) * 255.0) as u8;
                    }
                    out[3] = 255;
                }
            }
        }
    }
    image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| "The picture could not be made".to_owned())
}

/// One mesh picture in an item: its plan, the mesh once built, the turn, the image shown.
struct Viewer {
    plan: Plan,
    size: [u32; 2],
    turns: Cell<u32>,
    drawing: Cell<bool>,
    built: RefCell<Option<Arc<Geometry>>>,
    image: Signal<Option<ImageKey>>,
    status: Signal<Arc<str>>,
}

impl Viewer {
    /// Draws the picture for the current turn on a worker (building the mesh first, once), and
    /// shows it; a turn pressed meanwhile draws again when this one lands.
    fn draw(self: &Rc<Self>, w: &mut World) {
        if self.drawing.replace(true) {
            return;
        }
        let turns = self.turns.get();
        let held = self.built.borrow().clone();
        let (plan, size) = (self.plan.clone(), self.size);
        let this = self.clone();
        w.job(
            move || {
                let g = match held {
                    Some(g) => g,
                    None => Arc::new(plan.build()?),
                };
                let bytes = picture(&g, size, turns)?;
                Ok::<(Arc<Geometry>, Arc<[u8]>), String>((g, bytes))
            },
            move |w: &mut World, result: Result<(Arc<Geometry>, Arc<[u8]>), String>| {
                this.drawing.set(false);
                if !w.rt.signal_alive(this.image.id) {
                    return;
                }
                match result {
                    Ok((g, bytes)) => {
                        this.built.replace(Some(g));
                        if turns != this.turns.get() {
                            this.draw(w);
                            return;
                        }
                        let key = w.image_from_bytes(bytes);
                        w.set(this.image, Some(key));
                        w.set(this.status, "".into());
                    }
                    Err(reason) => w.set(this.status, reason.into()),
                }
            },
        );
    }
}

/// A mesh picture under `parent`: the image across the width, `size[1]` px high, "Rotate 3D
/// preview" and a line for the stages' findings. `None`, and nothing built, where mesh effects
/// are not made into geometry ([`shown`]) or for a box with an empty side.
pub fn preview(w: &mut World, parent: NodeIdx, plan: Plan, size: [u32; 2]) -> Option<NodeIdx> {
    if !shown() || size[0] == 0 || size[1] == 0 {
        return None;
    }
    let root = look::column(w, parent, 4.0);
    let image = w.signal(None);
    let status = w.signal(Arc::<str>::from("Building the mesh…"));
    let viewer = Rc::new(Viewer {
        plan,
        size,
        turns: Cell::new(0),
        drawing: Cell::new(false),
        built: RefCell::new(None),
        image,
        status,
    });
    let host = look::column(w, root, 0.0);
    let height = size[1].min(PICTURE_MAX[1]) as f32;
    look::keyed(
        w,
        host,
        move |w| w.get(image).into_iter().collect(),
        move |w, parent, key: &ImageKey| {
            w.image(
                parent,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(height)),
                Visual::NONE,
                *key,
                ImageFit::Contain,
            )
        },
    );
    let turned = viewer.clone();
    look::button(w, root, "Rotate 3D preview", move |w| {
        turned.turns.set((turned.turns.get() + 1) % 8);
        turned.draw(w);
    });
    look::status(w, root, "Mesh preview status", move |w| w.get(status));
    viewer.draw(w);
    Some(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fences_plan_has_the_stages_its_text_defines() {
        let text: Arc<str> = Arc::from(nucleus::shader_effect::spatial::MESH_SHADE);
        let plan = Plan::of_text(&text, Inputs::default());
        assert!(plan.generate.is_none() && plan.deform.is_none() && plan.shade.is_some());
        let generated: Arc<str> = Arc::from(nucleus::shader_effect::spatial::GENERATED_TRIANGLE);
        assert_eq!(
            Plan::of_text(&generated, Inputs::default())
                .generate
                .map(|g| g.1),
            Some(FENCE_VERTICES)
        );
    }

    #[test]
    fn the_products_presets_build_and_draw() {
        let settings = MeshSettings {
            shape: nucleus::shader_effect::spatial::Shape::Cuboid,
            deformation: Some(nucleus::shader_effect::spatial::Deformation {
                source: nucleus::shader_effect::spatial::DEFORM_SPHERE.into(),
                max_displacement: 0.25,
            }),
            geometry: None,
        };
        let program: Arc<str> = Arc::from(nucleus::shader_effect::spatial::MESH_SHADE);
        let g = Plan::of_effect(
            &settings,
            &program,
            Inputs {
                size: [240.0, 160.0],
                quantity: Some(3.0),
                ..Default::default()
            },
        )
        .build()
        .expect("builds");
        assert_eq!(g.colours.len(), g.vertices.len());
        let png = picture(&g, [240, 160], 1).expect("draws");
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
        let broken: Arc<str> = Arc::from(
            "fn shade_mesh(point: MeshPoint, inputs: ShaderInputs) -> vec4<f32> {\n    return vec4<f32>(1.0) * ;\n}",
        );
        let why = Plan::of_text(&broken, Inputs::default())
            .build()
            .expect_err("a parse error");
        assert!(why.starts_with("Line 2"), "{why}");
    }
}
