//! Several presentations of one content (Workspace stage 009; contract 03 tasks 03.T06 and
//! 03.T07, item D03.3; architecture M2).
//!
//! **One content, several presentations.** A content is one accepted source: a model document on
//! the one store, known by its id and the revision it was read at. A presentation binds it to a
//! place where it is seen: on a surface of the model ([`Anchor::Model`]: in a placement's frame,
//! moving with the model and never written into it) or pinned to the view ([`Anchor::Screen`]: a
//! corner of the output and an offset in logical pixels, the HUD). Each presentation has its own
//! anchor, its own layout ([`Layout`]: its size and the characters a line holds, readable at the
//! output's scale) and its own focus (the occurrence it has selected). One presentation owns
//! typed input at a time ([`Presentations::input`]); opening another does not take it, and
//! closing the owner returns it to the presentation that had it before.
//!
//! Opening another presentation makes no second content, Record or accepted state: every
//! presentation reads the same accepted revision, and what is drawn of it (its [`Readout`], the
//! draw product) is kept once in a [`Shared`] store keyed by the content and the revision, each
//! open presentation leasing it as a consumer. The second presentation reuses what the first
//! made. An edit makes a new revision: every presentation leases the new product and lets the old
//! one go, which is released once its last frame completed. Closing a presentation releases its
//! leases and nothing another presentation holds; closing the last leaves the product to its
//! fence ([`IN_FLIGHT`] frames), after which nothing is resident. The source is never written by
//! any of it.
//!
//! **One instance buffer for every view** (D03.3, M2.R5): a scene's occurrences are one World
//! instance table, one object row each in the one object buffer, and each view culls them into
//! its own list of rows, written into the one instance list of [`INSTANCE_LIST_CAPACITY`] rows
//! before its pass, with its origin in its own view block. Visibility and run-time state stay per
//! view. [`SharedScene`] counts what the GPU is given for the instances as the Stage allocates it
//! ([`InstanceMemory`]): a second view allocates nothing, where render copies per view (R0135)
//! would grow with views times occurrences.

use crate::camera::Camera;
use crate::gpu::{DrawIndexed, INSTANCE_LIST_CAPACITY, ObjectGpu, WorldViewGpu};
use crate::instances::{self, Instance, InstanceCulled, TableId};
use crate::math::{DVec3, Quat, Vec3};
use crate::mesh::{Meshes, unit_box};
use crate::population::IN_FLIGHT;
use crate::products::{Consumer, Demanded, ProductKey, Purpose, Shared, SharedStats, SourceKey};
use crate::scale::unit::trim;
use crate::world::{Material, Pose, World};
use lince_scene::doc::Document;
use lince_scene::ids::SlotId;
use std::sync::Arc;

/// Draw products kept at most: a readout and the one it replaces, with room to spare.
const SLOTS: usize = 4;
/// Bytes one draw product holds at most.
const SLOT_BYTES: usize = 64 << 10;
/// The most characters or lines a layout holds.
const MAX_COLUMNS: f64 = 4096.0;

/// A presentation's handle within its set: never saved, never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PresentationId(pub u32);

/// A corner of the view a screen presentation is pinned to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    /// Its name: "top right".
    pub fn name(self) -> &'static str {
        match self {
            Corner::TopLeft => "top left",
            Corner::TopRight => "top right",
            Corner::BottomLeft => "bottom left",
            Corner::BottomRight => "bottom right",
        }
    }
}

/// Where a presentation is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// On a surface of the model: in placement `frame`'s frame, at `at` in that frame's units.
    /// It moves with the model and is never written into it.
    Model { frame: SlotId, at: [f64; 3] },
    /// Pinned to the view: `offset` logical pixels in from `corner`.
    Screen { corner: Corner, offset: [f32; 2] },
}

/// How a presentation lays out what it reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// Width and height: metres on a model surface, logical pixels on the screen.
    pub size: [f64; 2],
    /// One character's advance, in the same measure.
    pub advance: f64,
    /// One line's height, in the same measure.
    pub line: f64,
    /// Pixels per logical pixel on the screen (the output's scale); 1 on a model surface, whose
    /// size is physical.
    pub scale: f64,
}

/// How many steps of `step` fit in `extent`: at least one, at most [`MAX_COLUMNS`].
fn fits(extent: f64, step: f64) -> usize {
    if !(extent.is_finite() && step.is_finite() && step > 0.0) {
        return 1;
    }
    (extent / step).floor().clamp(1.0, MAX_COLUMNS) as usize
}

/// `line` wrapped at spaces to `columns` characters onto `out`; a word longer than a line is cut.
fn wrap(line: &str, columns: usize, out: &mut Vec<String>) {
    let mut row = String::new();
    let mut len = 0usize;
    for word in line.split(' ') {
        let mut word: Vec<char> = word.chars().collect();
        while word.len() > columns {
            if len > 0 {
                out.push(std::mem::take(&mut row));
                len = 0;
            }
            let rest = word.split_off(columns);
            out.push(word.into_iter().collect());
            word = rest;
        }
        if len > 0 && len + 1 + word.len() > columns {
            out.push(std::mem::take(&mut row));
            len = 0;
        }
        if len > 0 {
            row.push(' ');
            len += 1;
        }
        row.extend(word.iter());
        len += word.len();
    }
    out.push(row);
}

impl Layout {
    /// Characters a line holds.
    pub fn columns(&self) -> usize {
        fits(self.size[0], self.advance)
    }

    /// Lines it shows.
    pub fn rows(&self) -> usize {
        fits(self.size[1], self.line)
    }

    /// The pixels it covers: its size times the scale.
    pub fn pixels(&self) -> [f64; 2] {
        [self.size[0] * self.scale, self.size[1] * self.scale]
    }

    /// `lines` laid out: each wrapped at a space to [`Layout::columns`], at most
    /// [`Layout::rows`] lines.
    pub fn lay_out(&self, lines: &[String]) -> Vec<String> {
        let columns = self.columns();
        let mut out = Vec::new();
        for line in lines {
            wrap(line, columns, &mut out);
        }
        out.truncate(self.rows());
        out
    }
}

/// What the content reads at one revision: the draw product every presentation leases and lays
/// out in its own way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Readout {
    pub revision: u64,
    pub lines: Vec<String>,
}

impl Readout {
    /// Bytes it holds (at least one).
    pub fn bytes(&self) -> usize {
        self.lines.iter().map(String::len).sum::<usize>().max(1)
    }
}

/// One presentation of the content.
#[derive(Clone, Debug, PartialEq)]
pub struct Presentation {
    pub id: PresentationId,
    pub name: String,
    pub anchor: Anchor,
    pub layout: Layout,
    /// Its own focus: the occurrence it has selected, never another presentation's.
    pub focus: Option<SlotId>,
    /// The draw product it leases.
    leased: Option<ProductKey>,
}

impl Presentation {
    /// The revision of the readout it leases.
    pub fn revision(&self) -> Option<u64> {
        self.leased.map(|k| k.source.revision)
    }
}

/// The presentations of one content, their input owner and the draw products they lease.
#[derive(Clone, Debug)]
pub struct Presentations {
    /// The content: its source's id (the document's).
    pub source: u128,
    views: Vec<Presentation>,
    /// The open presentations that had input, oldest first: the last one owns it.
    input: Vec<PresentationId>,
    products: Shared<Readout>,
    /// Frames run.
    frame: u64,
    next: u32,
}

/// A presentation as a consumer of draw products.
fn consumer(id: PresentationId) -> Consumer {
    Consumer(id.0)
}

impl Presentations {
    /// No presentation yet of the content `source`.
    pub fn new(source: u128) -> Presentations {
        Presentations {
            source,
            views: Vec::new(),
            input: Vec::new(),
            products: Shared::new(SLOTS, SLOT_BYTES),
            frame: 0,
            next: 0,
        }
    }

    fn key(&self, revision: u64) -> ProductKey {
        ProductKey {
            source: SourceKey {
                source: self.source,
                revision,
            },
            purpose: Purpose::Draw,
        }
    }

    /// Opens a presentation named `name` at `anchor` with `layout`. It reads nothing until the
    /// next frame, and takes input only when no other presentation has it.
    pub fn open(&mut self, name: &str, anchor: Anchor, layout: Layout) -> PresentationId {
        let id = PresentationId(self.next);
        self.next = self.next.saturating_add(1);
        self.views.push(Presentation {
            id,
            name: name.to_string(),
            anchor,
            layout,
            focus: None,
            leased: None,
        });
        self.input.insert(0, id);
        id
    }

    /// The open presentations, oldest first.
    pub fn open_presentations(&self) -> &[Presentation] {
        &self.views
    }

    pub fn get(&self, id: PresentationId) -> Option<&Presentation> {
        self.views.iter().find(|p| p.id == id)
    }

    fn get_mut(&mut self, id: PresentationId) -> Option<&mut Presentation> {
        self.views.iter_mut().find(|p| p.id == id)
    }

    /// Moves presentation `id` to `anchor` with `layout`; the content is not touched. False when
    /// it is not open.
    pub fn place(&mut self, id: PresentationId, anchor: Anchor, layout: Layout) -> bool {
        match self.get_mut(id) {
            Some(p) => {
                p.anchor = anchor;
                p.layout = layout;
                true
            }
            None => false,
        }
    }

    /// Presentation `id` selects `slot` (`None`: nothing), its own focus only. False when it is
    /// not open.
    pub fn focus(&mut self, id: PresentationId, slot: Option<SlotId>) -> bool {
        match self.get_mut(id) {
            Some(p) => {
                p.focus = slot;
                true
            }
            None => false,
        }
    }

    /// The presentation that owns typed input.
    pub fn input(&self) -> Option<PresentationId> {
        self.input.last().copied()
    }

    /// Gives typed input to `id`. False when it is not open.
    pub fn give_input(&mut self, id: PresentationId) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        self.input.retain(|i| *i != id);
        self.input.push(id);
        true
    }

    /// Where typed input goes: the presentation that owns it and the occurrence it selected.
    pub fn target(&self) -> Option<(PresentationId, SlotId)> {
        let id = self.input()?;
        Some((id, self.get(id)?.focus?))
    }

    /// One frame at content revision `revision`: each open presentation leases that revision's
    /// readout (made by `read` for the first that asks, reused by the others) and lets go of the
    /// one it leased before; what no presentation leases is released once its last frame
    /// completed, [`IN_FLIGHT`] frames later.
    pub fn frame(&mut self, revision: u64, read: &dyn Fn() -> Vec<String>) {
        self.frame = self.frame.saturating_add(1);
        let f = self.frame;
        let key = self.key(revision);
        for view in &mut self.views {
            let c = consumer(view.id);
            if matches!(self.products.demand(key, c, f), Demanded::Make) {
                let readout = Readout {
                    revision,
                    lines: read(),
                };
                let bytes = readout.bytes();
                self.products.fulfil(key, Arc::new(readout), bytes);
            }
            if let Some(old) = view.leased.replace(key)
                && old != key
            {
                self.products.release(old, c, f);
            }
        }
        let _released = self.products.frames_completed(f.saturating_sub(IN_FLIGHT));
    }

    /// Runs frames at `revision` until nothing waits for its fence, at most [`IN_FLIGHT`] + 1.
    /// How many ran.
    pub fn settle(&mut self, revision: u64, read: &dyn Fn() -> Vec<String>) -> u64 {
        let mut ran = 0;
        for _ in 0..=IN_FLIGHT {
            if self.products.retiring() == 0 {
                break;
            }
            self.frame(revision, read);
            ran += 1;
        }
        ran
    }

    /// Closes `id`: it lets go of what it leases (left to its fence) and of input, which returns
    /// to the presentation that had it before. False when it is not open.
    pub fn close(&mut self, id: PresentationId) -> bool {
        let Some(at) = self.views.iter().position(|p| p.id == id) else {
            return false;
        };
        self.views.remove(at);
        let _held = self.products.release_all(consumer(id), self.frame);
        self.input.retain(|i| *i != id);
        true
    }

    /// Presentations leasing the readout of `revision`.
    pub fn leases(&self, revision: u64) -> usize {
        self.products.consumers(self.key(revision))
    }

    /// Leases held by the open presentations, over every revision.
    pub fn leases_held(&self) -> usize {
        self.views
            .iter()
            .map(|p| self.products.demanded_by(consumer(p.id)).len())
            .sum()
    }

    /// Draw products resident: leased, or waiting for their last frame.
    pub fn resident(&self) -> usize {
        self.products.len()
    }

    /// Bytes of the draw products resident.
    pub fn resident_bytes(&self) -> usize {
        self.products.bytes()
    }

    /// Draw products no presentation leases, waiting for their last frame.
    pub fn retiring(&self) -> usize {
        self.products.retiring()
    }

    /// What the draw products did since the set was made.
    pub fn stats(&self) -> SharedStats {
        self.products.stats
    }

    /// What presentation `id` shows: the revision it reads and that readout laid out in its own
    /// layout.
    pub fn shown(&self, id: PresentationId) -> Option<(u64, Vec<String>)> {
        let p = self.get(id)?;
        let r = self.products.get(p.leased?)?;
        Some((r.revision, p.layout.lay_out(&r.lines)))
    }
}

/// A placement's name: its definition's.
fn name(doc: &Document, slot: SlotId) -> String {
    doc.placements
        .get(&slot)
        .and_then(|p| doc.definitions.get(&p.definition))
        .map(|d| d.name.to_string())
        .unwrap_or_else(|| slot.to_string())
}

/// What a document reads, a line per placement in key order: its definition's name and where it
/// is ("Part 2 at (0.75, 0, 0) m" in the root frame, "… in Specimen" in a parent's).
pub fn readout(doc: &Document) -> Vec<String> {
    doc.placements
        .iter()
        .map(|(slot, p)| {
            let [x, y, z] = p.pose.coordinates().map(|c| trim(c.metres));
            let place = match p.parent {
                None => "m".to_string(),
                Some(parent) => format!("in {}", name(doc, parent)),
            };
            format!("{} at ({x}, {y}, {z}) {place}", name(doc, *slot))
        })
        .collect()
}

/// `n` with its thousands grouped: "10,000".
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// World units per metre (the Stage's).
const UNITS_PER_METRE: f64 = 100.0;
/// An occurrence's box: 20 cm on a side, in units.
const BOX: f32 = 20.0;
/// The views' height, pixels.
const HEIGHT_PX: f32 = 1080.0;

/// What the GPU holds for a scene's instances.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Held {
    /// The object rows: one per occurrence ([`ObjectGpu`], 72 bytes), in the one object buffer.
    ObjectRows,
    /// The instance list: [`INSTANCE_LIST_CAPACITY`] object rows, written by each view in turn
    /// before its pass.
    InstanceList,
}

/// GPU memory for a scene's instances, counted when it is allocated, as the Stage's world memory
/// makes it (`lince_stage::gpu::world::WorldMemory`): an object buffer the size of the object
/// table and one instance list of fixed capacity. A view's list and its view block go through the
/// frame's staging ring: written each frame, never allocated.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstanceMemory {
    /// Each buffer held and its bytes.
    pub held: Vec<(Held, u64)>,
    /// Allocations made: a buffer made, or made again larger.
    pub allocations: u32,
    /// Bytes written into the instance list: each view's rows, each frame.
    pub list_bytes_written: u64,
    /// Bytes of object rows uploaded.
    pub row_bytes_uploaded: u64,
    /// Bytes of view blocks written: one per view and frame.
    pub view_bytes_written: u64,
}

impl InstanceMemory {
    /// Bytes held in all.
    pub fn bytes(&self) -> u64 {
        self.held.iter().map(|(_, b)| *b).sum()
    }

    /// Bytes of one buffer.
    pub fn of(&self, held: Held) -> u64 {
        self.held
            .iter()
            .find(|(h, _)| *h == held)
            .map_or(0, |(_, b)| *b)
    }

    /// `held` holds at least `bytes`: made, or made again larger.
    fn ensure(&mut self, held: Held, bytes: u64) {
        match self.held.iter_mut().find(|(h, _)| *h == held) {
            Some((_, have)) if *have >= bytes => {}
            Some((_, have)) => {
                *have = bytes;
                self.allocations = self.allocations.saturating_add(1);
            }
            None => {
                self.held.push((held, bytes));
                self.allocations = self.allocations.saturating_add(1);
            }
        }
    }
}

/// One view of a [`SharedScene`]: its own camera, cull, list and draws (its visibility and
/// run-time state).
#[derive(Clone, Debug)]
struct SceneView {
    camera: Camera,
    scratch: instances::Scratch,
    culled: InstanceCulled,
    list: Vec<u32>,
    cmds: Vec<DrawIndexed>,
}

/// What one view drew in a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewDrawn {
    pub visible: u32,
    pub drawn: u32,
    pub draws: u32,
    pub dropped: u32,
    /// Entries of its list.
    pub list: u32,
}

/// A camera at `pos` looking at `target`.
fn looking(pos: DVec3, target: DVec3) -> Camera {
    let d = (target - pos).as_vec3().normalize_or_zero();
    let pitch = d.z.clamp(-1.0, 1.0).asin();
    let yaw = d.x.atan2(-d.y);
    Camera::from_yaw_pitch(pos, yaw, pitch, 1.0, 0.5, 16.0 / 9.0)
}

/// A document's placements as occurrences: a box at each, z up (the document's y is up).
fn occurrences_of(doc: &Document) -> Vec<Instance> {
    doc.placements
        .values()
        .map(|p| {
            let [x, y, z] = p.pose.coordinates().map(|c| c.metres * UNITS_PER_METRE);
            Instance::at(Pose {
                pos: DVec3::new(x, z, y),
                rot: Quat::IDENTITY,
                scale: Vec3::splat(BOX),
            })
        })
        .collect()
}

/// A scene's occurrences as one population in one World, drawn by any number of views.
pub struct SharedScene {
    pub world: World,
    pub meshes: Meshes,
    pub table: TableId,
    pub memory: InstanceMemory,
    /// The population's centre and the distance from it to its farthest occurrence, units.
    pub centre: DVec3,
    pub reach: f64,
    views: Vec<Option<SceneView>>,
}

impl SharedScene {
    /// `doc`'s placements as one population, no view open: its object rows uploaded and the
    /// instance list made, as the Stage does when the world is made.
    pub fn of(doc: &Document) -> SharedScene {
        let mut meshes = Meshes::default();
        let mesh = meshes.add(&unit_box());
        let _uploads = meshes.take_uploads(usize::MAX);
        let occurrences = occurrences_of(doc);
        let n = occurrences.len().max(1) as f64;
        let centre = occurrences
            .iter()
            .fold(DVec3::ZERO, |sum, i| sum + i.pose.pos)
            / n;
        let reach = occurrences
            .iter()
            .map(|i| (i.pose.pos - centre).length())
            .fold(1.0, f64::max);
        let mut world = World::new();
        let material = world.add_material(Material::lit([0.6, 0.58, 0.52], 0.7));
        let table = world.add_instances(mesh, material, occurrences, &meshes);
        let mut scene = SharedScene {
            world,
            meshes,
            table,
            memory: InstanceMemory::default(),
            centre,
            reach,
            views: Vec::new(),
        };
        scene
            .memory
            .ensure(Held::InstanceList, u64::from(INSTANCE_LIST_CAPACITY) * 4);
        scene.upload_rows();
        scene
    }

    /// Occurrences shown.
    pub fn occurrences(&self) -> usize {
        self.world.instances().occurrences()
    }

    /// The object buffer holds every row; dirty rows are uploaded once, whichever views show them.
    fn upload_rows(&mut self) {
        let rows = self.world.objects.len() as u64;
        self.memory
            .ensure(Held::ObjectRows, rows * size_of::<ObjectGpu>() as u64);
        let uploaded: u64 = self
            .world
            .objects
            .take_dirty()
            .iter()
            .map(|(_, b)| b.len() as u64)
            .sum();
        self.memory.row_bytes_uploaded += uploaded;
    }

    /// A camera from the direction `from` (in reaches from the centre) looking at the centre.
    pub fn camera(&self, from: DVec3) -> Camera {
        looking(self.centre + from * self.reach, self.centre)
    }

    /// Opens a view from `camera`, with its own cull, list and draws; nothing is allocated for
    /// its instances. Its index.
    pub fn open_view(&mut self, camera: Camera) -> usize {
        self.views.push(Some(SceneView {
            camera,
            scratch: instances::Scratch::default(),
            culled: InstanceCulled::default(),
            list: Vec::new(),
            cmds: Vec::new(),
        }));
        self.views.len() - 1
    }

    /// Closes view `k`: its own state goes, the shared buffers stay. False when it is not open.
    pub fn close_view(&mut self, k: usize) -> bool {
        self.views.get_mut(k).and_then(Option::take).is_some()
    }

    /// Views open.
    pub fn open_views(&self) -> usize {
        self.views.iter().flatten().count()
    }

    /// One frame: each open view culls the population, writes its list of rows into the one
    /// instance list (at most its capacity) and its view block; dirty object rows are uploaded
    /// once. What each open view drew, in view order.
    pub fn frame(&mut self) -> Vec<ViewDrawn> {
        let row_limit = u32::try_from(self.world.objects.len()).unwrap_or(u32::MAX);
        let mut out = Vec::with_capacity(self.views.len());
        for v in self.views.iter_mut().flatten() {
            instances::cull_view(
                &self.world,
                &self.meshes,
                &v.camera,
                HEIGHT_PX,
                &mut v.scratch,
                &mut v.culled,
            );
            let done = v.culled.commands(
                0,
                &self.meshes,
                row_limit,
                INSTANCE_LIST_CAPACITY,
                &mut v.list,
                &mut v.cmds,
            );
            // Copied into the one instance list before the view's pass; its view block rides the
            // staging ring with it.
            self.memory.list_bytes_written += v.list.len() as u64 * 4;
            self.memory.view_bytes_written += size_of::<WorldViewGpu>() as u64;
            out.push(ViewDrawn {
                visible: v.culled.visible,
                drawn: done.drawn,
                draws: done.draws,
                dropped: done.dropped,
                list: u32::try_from(v.list.len()).unwrap_or(u32::MAX),
            });
        }
        self.upload_rows();
        out
    }

    /// One immutable object table is submitted to all Stage cameras. Clipping
    /// is per pass, so no camera gets a private copy of any instance.
    pub fn stage_views(&self) -> Vec<std::sync::Arc<lince_wire::scale::ScaleView>> {
        use lince_wire::scale::{ScaleInstance, ScaleMesh, ScaleView};
        use std::sync::Arc;
        let cube = unit_box();
        let mesh = Arc::new(ScaleMesh {
            vertices: cube.vertices.into(),
            indices: cube.indices.into(),
        });
        let Some(table) = self.world.instances().get(self.table) else {
            return Vec::new();
        };
        let instances: Arc<[ScaleInstance]> = (0..table.len() as u32)
            .filter_map(|index| {
                let instance = table.instance(index)?;
                let (model, cell) = instance.pose.model();
                Some(ScaleInstance {
                    frame: 0,
                    index,
                    model,
                    cell,
                    tint: 0xffb5c2d7,
                    mesh: mesh.clone(),
                })
            })
            .collect();
        self.views
            .iter()
            .flatten()
            .map(|v| {
                let (cell, off) = v.camera.split();
                Arc::new(ScaleView {
                    atoms: None,
                    tiles: Default::default(),
                    root: 0,
                    metres_per_unit: 1. / UNITS_PER_METRE,
                    cell,
                    off,
                    projection: v.camera.rel_to_clip(),
                    near: v.camera.near,
                    size: [480, 270],
                    instances: instances.clone(),
                })
            })
            .collect()
    }

    /// The rows open view `k` drew last, its own list.
    pub fn list(&self, k: usize) -> Option<&[u32]> {
        self.views.get(k)?.as_ref().map(|v| v.list.as_slice())
    }

    /// Bytes that render copies of the instances for `views` views would take (R0135's way, which
    /// D03.3 replaces): an object row per occurrence per view.
    pub fn copies_bytes(&self, views: usize) -> u64 {
        views as u64 * self.occurrences() as u64 * size_of::<ObjectGpu>() as u64
    }
}

#[cfg(test)]
mod tests;
