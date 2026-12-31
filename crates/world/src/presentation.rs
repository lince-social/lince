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

const SLOTS: usize = 4;
const SLOT_BYTES: usize = 64 << 10;
const MAX_COLUMNS: f64 = 4096.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PresentationId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub fn name(self) -> &'static str {
        match self {
            Corner::TopLeft => "top left",
            Corner::TopRight => "top right",
            Corner::BottomLeft => "bottom left",
            Corner::BottomRight => "bottom right",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    Model { frame: SlotId, at: [f64; 3] },
    Screen { corner: Corner, offset: [f32; 2] },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub size: [f64; 2],
    pub advance: f64,
    pub line: f64,
    pub scale: f64,
}

fn fits(extent: f64, step: f64) -> usize {
    if !(extent.is_finite() && step.is_finite() && step > 0.0) {
        return 1;
    }
    (extent / step).floor().clamp(1.0, MAX_COLUMNS) as usize
}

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
    pub fn columns(&self) -> usize {
        fits(self.size[0], self.advance)
    }

    pub fn rows(&self) -> usize {
        fits(self.size[1], self.line)
    }

    pub fn pixels(&self) -> [f64; 2] {
        [self.size[0] * self.scale, self.size[1] * self.scale]
    }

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Readout {
    pub revision: u64,
    pub lines: Vec<String>,
}

impl Readout {
    pub fn bytes(&self) -> usize {
        self.lines.iter().map(String::len).sum::<usize>().max(1)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Presentation {
    pub id: PresentationId,
    pub name: String,
    pub anchor: Anchor,
    pub layout: Layout,
    pub focus: Option<SlotId>,
    leased: Option<ProductKey>,
}

impl Presentation {
    pub fn revision(&self) -> Option<u64> {
        self.leased.map(|k| k.source.revision)
    }
}

#[derive(Clone, Debug)]
pub struct Presentations {
    pub source: u128,
    views: Vec<Presentation>,
    input: Vec<PresentationId>,
    products: Shared<Readout>,
    frame: u64,
    next: u32,
}

fn consumer(id: PresentationId) -> Consumer {
    Consumer(id.0)
}

impl Presentations {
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

    pub fn open_presentations(&self) -> &[Presentation] {
        &self.views
    }

    pub fn get(&self, id: PresentationId) -> Option<&Presentation> {
        self.views.iter().find(|p| p.id == id)
    }

    fn get_mut(&mut self, id: PresentationId) -> Option<&mut Presentation> {
        self.views.iter_mut().find(|p| p.id == id)
    }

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

    pub fn focus(&mut self, id: PresentationId, slot: Option<SlotId>) -> bool {
        match self.get_mut(id) {
            Some(p) => {
                p.focus = slot;
                true
            }
            None => false,
        }
    }

    pub fn input(&self) -> Option<PresentationId> {
        self.input.last().copied()
    }

    pub fn give_input(&mut self, id: PresentationId) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        self.input.retain(|i| *i != id);
        self.input.push(id);
        true
    }

    pub fn target(&self) -> Option<(PresentationId, SlotId)> {
        let id = self.input()?;
        Some((id, self.get(id)?.focus?))
    }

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

    pub fn close(&mut self, id: PresentationId) -> bool {
        let Some(at) = self.views.iter().position(|p| p.id == id) else {
            return false;
        };
        self.views.remove(at);
        let _held = self.products.release_all(consumer(id), self.frame);
        self.input.retain(|i| *i != id);
        true
    }

    pub fn leases(&self, revision: u64) -> usize {
        self.products.consumers(self.key(revision))
    }

    pub fn leases_held(&self) -> usize {
        self.views
            .iter()
            .map(|p| self.products.demanded_by(consumer(p.id)).len())
            .sum()
    }

    pub fn resident(&self) -> usize {
        self.products.len()
    }

    pub fn resident_bytes(&self) -> usize {
        self.products.bytes()
    }

    pub fn retiring(&self) -> usize {
        self.products.retiring()
    }

    pub fn stats(&self) -> SharedStats {
        self.products.stats
    }

    pub fn shown(&self, id: PresentationId) -> Option<(u64, Vec<String>)> {
        let p = self.get(id)?;
        let r = self.products.get(p.leased?)?;
        Some((r.revision, p.layout.lay_out(&r.lines)))
    }
}

fn name(doc: &Document, slot: SlotId) -> String {
    doc.placements
        .get(&slot)
        .and_then(|p| doc.definitions.get(&p.definition))
        .map(|d| d.name.to_string())
        .unwrap_or_else(|| slot.to_string())
}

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

const UNITS_PER_METRE: f64 = 100.0;
const BOX: f32 = 20.0;
const HEIGHT_PX: f32 = 1080.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Held {
    ObjectRows,
    InstanceList,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstanceMemory {
    pub held: Vec<(Held, u64)>,
    pub allocations: u32,
    pub list_bytes_written: u64,
    pub row_bytes_uploaded: u64,
    pub view_bytes_written: u64,
}

impl InstanceMemory {
    pub fn bytes(&self) -> u64 {
        self.held.iter().map(|(_, b)| *b).sum()
    }

    pub fn of(&self, held: Held) -> u64 {
        self.held
            .iter()
            .find(|(h, _)| *h == held)
            .map_or(0, |(_, b)| *b)
    }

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

#[derive(Clone, Debug)]
struct SceneView {
    camera: Camera,
    scratch: instances::Scratch,
    culled: InstanceCulled,
    list: Vec<u32>,
    cmds: Vec<DrawIndexed>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewDrawn {
    pub visible: u32,
    pub drawn: u32,
    pub draws: u32,
    pub dropped: u32,
    pub list: u32,
}

fn looking(pos: DVec3, target: DVec3) -> Camera {
    let d = (target - pos).as_vec3().normalize_or_zero();
    let pitch = d.z.clamp(-1.0, 1.0).asin();
    let yaw = d.x.atan2(-d.y);
    Camera::from_yaw_pitch(pos, yaw, pitch, 1.0, 0.5, 16.0 / 9.0)
}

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

pub struct SharedScene {
    pub world: World,
    pub meshes: Meshes,
    pub table: TableId,
    pub memory: InstanceMemory,
    pub centre: DVec3,
    pub reach: f64,
    views: Vec<Option<SceneView>>,
}

impl SharedScene {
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

    pub fn occurrences(&self) -> usize {
        self.world.instances().occurrences()
    }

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

    pub fn camera(&self, from: DVec3) -> Camera {
        looking(self.centre + from * self.reach, self.centre)
    }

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

    pub fn close_view(&mut self, k: usize) -> bool {
        self.views.get_mut(k).and_then(Option::take).is_some()
    }

    pub fn open_views(&self) -> usize {
        self.views.iter().flatten().count()
    }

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
                    texels: Default::default(),
                    unlit: false,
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

    pub fn list(&self, k: usize) -> Option<&[u32]> {
        self.views.get(k)?.as_ref().map(|v| v.list.as_slice())
    }

    pub fn copies_bytes(&self, views: usize) -> u64 {
        views as u64 * self.occurrences() as u64 * size_of::<ObjectGpu>() as u64
    }
}

#[cfg(test)]
mod tests;
