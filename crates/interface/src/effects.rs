use std::cell::RefCell;
mod feeds;
pub(crate) mod floating;
pub mod mesh;
pub mod volume;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::bus::{FieldId, RecordId, SubDemand, SubId};
use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use nucleus::shader_effect::spatial::Mode;

pub struct LightReadings(pub Rc<dyn Fn(Vec<(ItemId, Option<lince_scene::spatial::TaskReading>)>)>);

pub fn task_reading(
    r: nucleus::shader_effect::ResolvedInputs,
) -> lince_scene::spatial::TaskReading {
    use nucleus::shader_effect::TaskState;
    lince_scene::spatial::TaskReading {
        pending: r.task == TaskState::Pending,
        completed: r.task == TaskState::Completed,
        progress: r.progress,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placing {
    Item,
    Material,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chosen {
    pub name: Arc<str>,
    pub text: Arc<str>,
    pub program: Arc<str>,
    pub placing: Placing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Inputs {
    pub size: [f32; 2],
    pub quantity: Option<f32>,
    pub numeric: [f32; 8],
    pub numeric_present: [u32; 8],
    pub mapped: nucleus::shader_effect::ResolvedInputs,
    pub still: bool,
}

impl Inputs {
    pub(crate) fn new(size: [f32; 2], quantity: Option<f32>) -> Self {
        Self {
            size,
            quantity,
            ..Default::default()
        }
    }

    pub(crate) fn with_numeric(
        mut self,
        values: &nucleus::shader_effect::bindings::NumericValues,
    ) -> Self {
        (self.numeric, self.numeric_present) = values.gpu();
        self
    }

    pub(crate) fn readings(&self) -> Option<lince_wire::effect_inputs::EffectInputs> {
        if !lince_wire::effect_inputs::enabled() {
            return None;
        }
        let readings =
            lince_wire::effect_inputs::EffectInputs::new(self.numeric, self.numeric_present);
        (!readings.is_empty()).then_some(readings)
    }
}

const READINGS_PARAMS: &str =
    ", lince_n0: vec4<f32>, lince_n1: vec4<f32>, lince_p0: vec4<u32>, lince_p1: vec4<u32>";
const READINGS_ARGS: &str = "lince_n0, lince_n1, lince_p0, lince_p1";
const NO_READINGS: &str = "vec4<f32>(0.0), vec4<f32>(0.0), vec4<u32>(0u), vec4<u32>(0u)";

fn with_readings(
    program: String,
    readings: Option<lince_wire::effect_inputs::EffectInputs>,
) -> String {
    match readings {
        Some(readings) => lince_wire::effect_inputs::marked(&program, &readings),
        None => program,
    }
}

fn takes_readings(text: &str) -> bool {
    text.find("fn shade(").is_some_and(|at| {
        let params = &text[at..];
        params[..params.find(')').unwrap_or(params.len())].contains("vec4<u32>")
    })
}

#[cfg(test)]
fn choose(extension: &str, quantity: Option<&str>, inputs: Inputs) -> Option<Chosen> {
    let ext: nucleus::shader_effect::Extension = serde_json::from_str(extension).ok()?;
    let effect = ext.selected(None)?;
    choose_effect(effect, quantity, inputs, &Default::default())
}

fn choose_effect(
    effect: &nucleus::shader_effect::Effect,
    quantity: Option<&str>,
    inputs: Inputs,
    numbers: &nucleus::shader_effect::bindings::NumericValues,
) -> Option<Chosen> {
    use nucleus::shader_effect::spatial::Mode;
    let name = effect.selected_with_inputs(
        quantity.and_then(nucleus::shader_effect::quantity_text),
        numbers,
    );
    let text: Arc<str> = Arc::from(effect.programs.get(name)?.as_str());
    let placing = match effect.mode {
        Mode::Surface => Placing::Item,
        Mode::Mesh(_) => Placing::Material,
        Mode::Volume(ref settings) => return volume::chosen(name, text, settings, inputs),
    };
    Some(Chosen {
        name: Arc::from(name),
        program: Arc::from(program(&text, inputs)),
        text,
        placing,
    })
}

pub fn program_text(
    extension: &str,
    quantity: Option<&str>,
    name: Option<&str>,
) -> Option<(Arc<str>, Arc<str>)> {
    let ext: nucleus::shader_effect::Extension = serde_json::from_str(extension).ok()?;
    let effect = ext.selected(None)?;
    let name = name
        .filter(|n| effect.programs.contains_key(*n))
        .unwrap_or_else(|| {
            effect.selected(quantity.and_then(nucleus::shader_effect::quantity_text))
        });
    Some((
        Arc::from(name),
        Arc::from(effect.programs.get(name)?.as_str()),
    ))
}

const RECORD_SHADE: &str = "lince_record_shade";

const INPUTS_STRUCT: &str = "struct ShaderInputs { size: vec2<f32>, time: f32, delta: f32, mouse: vec4<f32>, quantity: f32, quantity_present: u32, task_state: u32, effect_strength: f32, motion_allowed: u32, progress: f32, progress_present: u32, padding: u32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32> };";

fn float(v: f32) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let s = format!("{v:?}");
    if s.contains(['.', 'e']) {
        s
    } else {
        format!("{s}.0")
    }
}

pub fn program(text: &str, inputs: Inputs) -> String {
    let Some(at) = text.find("fn shade(") else {
        return text.to_string();
    };
    let params_end = text[at..].find(')').map_or(text.len(), |e| at + e);
    if !text[at..params_end].contains("ShaderInputs") {
        return if takes_readings(text) {
            with_readings(text.to_string(), inputs.readings())
        } else {
            text.to_string()
        };
    }
    let readings = inputs.readings();
    let (params, args) = if readings.is_some() {
        (READINGS_PARAMS, READINGS_ARGS)
    } else {
        ("", NO_READINGS)
    };
    let mut out = String::with_capacity(text.len() + 640);
    out.push_str(&text[..at]);
    out.push_str("fn ");
    out.push_str(RECORD_SHADE);
    out.push('(');
    out.push_str(&text[at + "fn shade(".len()..]);
    out.push('\n');
    if !text.contains("struct ShaderInputs") {
        out.push_str(INPUTS_STRUCT);
        out.push('\n');
    }
    let (q, present) = inputs.quantity.map_or((0.0, 0), |q| (q, 1));
    out.push_str(&format!(
        "fn shade(uv: vec2<f32>, t: f32{params}) -> vec4<f32> {{ return {RECORD_SHADE}(uv, ShaderInputs(vec2<f32>({}, {}), t, 0.016, vec4<f32>(0.0), {}, {present}u, 0u, 1.0, 1u, 0.0, 0u, 0u, {args})); }}\n",
        float(inputs.size[0]),
        float(inputs.size[1]),
        float(q)
    ));
    with_readings(out, readings)
}

pub fn report(record: RecordId, text: &str) -> (u64, u64) {
    (record, lince_wire::source_revision(text))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Show {
        item: ItemId,
        program: Arc<str>,
        report: (u64, u64),
        mesh: bool,
    },
    Snapshot {
        item: ItemId,
        program: Arc<str>,
        report: (u64, u64),
        mesh: bool,
    },
    Hide {
        item: ItemId,
    },
}

type Want = (Arc<str>, (u64, u64), bool, bool);

#[derive(Clone, Debug, PartialEq)]
pub struct Edited {
    pub name: Arc<str>,
    pub text: Arc<str>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Held {
    Waiting,
    Absent,
    Effect {
        extension: Arc<str>,
        quantity: Option<Arc<str>>,
    },
}

#[derive(Clone, PartialEq, Eq)]
enum PreviewTarget {
    Local(RecordId),
    Organ { organ: Arc<str>, uid: Arc<str> },
}

struct CastlePreview {
    owner: ItemId,
    cell: Option<Arc<str>>,
    target: PreviewTarget,
    source: Arc<str>,
    inputs: Inputs,
    mode: Mode,
    report: (u64, u64),
}

impl CastlePreview {
    fn want(&self, item: ItemId, bodies: &mesh::Bodies, size: [f32; 2], frozen: bool) -> Want {
        let inputs = Inputs {
            size,
            still: frozen,
            ..self.inputs
        };
        if let Mode::Mesh(settings) = &self.mode {
            bodies.want(item, mesh::Plan::of_effect(settings, &self.source, inputs));
        }
        let source = match &self.mode {
            Mode::Volume(settings) => volume::marked(
                &volume::program(&self.source, inputs, settings.density),
                settings.quality.steps(),
            ),
            Mode::Surface | Mode::Mesh(_) => program(&self.source, inputs),
        };
        (
            source.into(),
            self.report,
            matches!(self.mode, Mode::Mesh(_)),
            frozen,
        )
    }
}

pub struct Installed {
    sub: SubId,
    extension: Option<FieldId>,
    quantity: Option<FieldId>,
    shown: RefCell<HashMap<ItemId, Want>>,
    edited: RefCell<HashMap<RecordId, Edited>>,
    castles: RefCell<Vec<CastlePreview>>,
    feeds: RefCell<HashMap<Option<Arc<str>>, feeds::Feeds>>,
    bodies: mesh::Bodies,
    floating: floating::Floating,
    send: Rc<dyn Fn(Vec<Change>)>,
    readings: RefCell<HashMap<ItemId, nucleus::shader_effect::ResolvedInputs>>,
    next_readings: RefCell<HashMap<ItemId, nucleus::shader_effect::ResolvedInputs>>,
    send_readings: Option<Rc<dyn Fn(Vec<(ItemId, Option<lince_scene::spatial::TaskReading>)>)>>,
}

impl Installed {
    pub fn held(&self, w: &mut World, record: RecordId) -> Held {
        let keys = w.sub_keys(self.sub);
        let Some(sub) = w.store.subs.get(&self.sub) else {
            return Held::Waiting;
        };
        let answered = sub.rev > 0;
        if !keys
            .iter()
            .any(|key| sub.records.get(key).copied().unwrap_or(*key) == record)
        {
            return if answered {
                Held::Absent
            } else {
                Held::Waiting
            };
        }
        let (extension, quantity) = cells(w, self, record);
        Held::Effect {
            extension,
            quantity,
        }
    }

    pub fn preview(&self, w: &mut World, record: RecordId, edit: Option<Edited>) -> bool {
        let report = edit.as_ref().map(|e| report(record, &e.text));
        match edit {
            Some(e) => self.edited.borrow_mut().insert(record, e),
            None => self.edited.borrow_mut().remove(&record),
        };
        let (wanted, _) = w.untrack(|w| wanted(w, self, None));
        self.show(wanted);
        report.is_some_and(|r| {
            self.floating.has_report(r)
                || self
                    .shown
                    .borrow()
                    .values()
                    .any(|(_, shown, _, _)| *shown == r)
        })
    }

    pub fn castle_preview(
        &self,
        w: &mut World,
        owner: ItemId,
        draft: Option<(RecordId, Arc<str>, Inputs, Mode)>,
    ) -> bool {
        self.replace_castle(
            w,
            owner,
            draft
                .map(|(id, source, inputs, mode)| (PreviewTarget::Local(id), source, inputs, mode)),
        )
    }

    pub fn remote_castle_preview(
        &self,
        w: &mut World,
        owner: ItemId,
        organ: &str,
        uid: &str,
        source: Arc<str>,
        inputs: Inputs,
        mode: Mode,
    ) -> bool {
        let target = PreviewTarget::Organ {
            organ: organ.into(),
            uid: uid.into(),
        };
        self.replace_castle(w, owner, Some((target, source, inputs, mode)))
    }

    fn replace_castle(
        &self,
        w: &mut World,
        owner: ItemId,
        draft: Option<(PreviewTarget, Arc<str>, Inputs, Mode)>,
    ) -> bool {
        let mut castles = self.castles.borrow_mut();
        let before = castles.len();
        castles.retain(|p| p.owner != owner);
        if let Some((target, source, inputs, mode)) = draft.filter(|_| w.items.contains_key(&owner))
        {
            let cell = w.cell_source(owner).cloned();
            let record = match &target {
                PreviewTarget::Local(id) => *id,
                PreviewTarget::Organ { organ, uid } => {
                    let key = serde_json::json!([
                        "shader.remote",
                        cell.as_deref(),
                        organ.as_ref(),
                        uid.as_ref()
                    ]);
                    lince_wire::source_revision(&key.to_string())
                }
            };
            let report = report(record, &source);
            castles.push(CastlePreview {
                owner,
                cell,
                target,
                source,
                inputs,
                mode,
                report,
            });
        } else if before == castles.len() {
            return false;
        }
        drop(castles);
        let (wanted, shown) = w.untrack(|w| wanted(w, self, Some(owner)));
        self.show(wanted);
        shown
    }

    fn show(&self, wanted: HashMap<ItemId, Want>) {
        let changes = changes(&self.shown.borrow(), &wanted);
        if !changes.is_empty() {
            *self.shown.borrow_mut() = wanted;
            (self.send)(changes);
        }
        if let Some(send) = &self.send_readings {
            let next = self.next_readings.borrow();
            let mut sent = self.readings.borrow_mut();
            let mut out: Vec<(ItemId, Option<lince_scene::spatial::TaskReading>)> = next
                .iter()
                .filter(|(item, r)| sent.get(*item) != Some(*r))
                .map(|(item, r)| (*item, Some(task_reading(*r))))
                .collect();
            out.extend(
                sent.keys()
                    .filter(|item| !next.contains_key(*item))
                    .map(|item| (*item, None)),
            );
            if !out.is_empty() {
                out.sort_by_key(|(item, _)| *item);
                sent.clone_from(&next);
                drop((next, sent));
                send(out);
            }
        }
    }
}

fn cells(w: &mut World, e: &Installed, record: RecordId) -> (Arc<str>, Option<Arc<str>>) {
    let ext = e
        .extension
        .map(|f| w.cell(record, f).display())
        .unwrap_or_default();
    let qty: Option<Arc<str>> = e
        .quantity
        .map(|f| w.cell(record, f).display())
        .filter(|q| !q.is_empty())
        .map(|q| Arc::from(q.replace('\u{2212}', "-")));
    (ext, qty)
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Installed")
            .field("sub", &self.sub)
            .field("shown", &self.shown.borrow().len())
            .finish_non_exhaustive()
    }
}

impl Installed {
    pub(crate) fn projection_effect(&self, item: ItemId) -> Option<((u64, u64), Arc<str>, bool)> {
        let own = self
            .shown
            .borrow()
            .get(&item)
            .map(|(program, report, is_mesh, frozen)| {
                (*report, program.clone(), *frozen, *is_mesh)
            });
        let (report, program, frozen, is_mesh) = own.or_else(|| self.floating.projection(item))?;
        (!is_mesh || !mesh::shown()).then_some((report, program, frozen))
    }

    pub fn shown_reports(&self) -> Vec<(ItemId, (u64, u64), bool)> {
        self.shown
            .borrow()
            .iter()
            .map(|(item, want)| (*item, want.1, want.2))
            .collect()
    }
}

const MOST: u32 = 4_096;

pub fn install(w: &mut World, send: Rc<dyn Fn(Vec<Change>)>) {
    let sub = w.own_sub();
    let (extension, quantity) = (w.schema.id("extension"), w.schema.id("quantity"));
    let fields: Arc<[FieldId]> = [extension, quantity].into_iter().flatten().collect();
    w.subscribe(
        sub,
        Arc::from(crate::adapter::effects::query()),
        SubDemand {
            live: true,
            window: 0..MOST,
            fields,
            keys_only: false,
        },
    );
    let send_readings = w.ext::<LightReadings>().map(|r| r.0.clone());
    let installed = Rc::new(Installed {
        sub,
        extension,
        quantity,
        shown: RefCell::new(HashMap::new()),
        edited: RefCell::new(HashMap::new()),
        castles: RefCell::default(),
        feeds: RefCell::default(),
        bodies: mesh::Bodies::default(),
        floating: floating::Floating::new(w),
        send,
        readings: RefCell::default(),
        next_readings: RefCell::default(),
        send_readings,
    });
    w.set_ext(installed.clone());
    if w.ext::<floating::ToStage>().is_some() {
        let effects = installed.clone();
        w.set_ext(Rc::new(lince_content::effect_preview::RecordInset(
            Rc::new(move |w, id| effects.floating.inset(w, id)),
        )));
    }
    let root = w.rt.root();
    w.within(root, |w| {
        w.effect(move |w| {
            let (wanted, _) = wanted(w, &installed, None);
            installed.show(wanted);
        });
    });
}

fn wanted(
    w: &mut World,
    e: &Installed,
    requested: Option<ItemId>,
) -> (HashMap<ItemId, Want>, bool) {
    e.bodies.begin();
    e.next_readings.borrow_mut().clear();
    let mut shown = false;
    let _ = w.placed_signal();
    let keys = w.sub_keys(e.sub);
    let mut by_record: HashMap<RecordId, (Arc<str>, Option<Arc<str>>)> = HashMap::new();
    for key in keys {
        let record = w
            .store
            .subs
            .get(&e.sub)
            .and_then(|s| s.records.get(&key).copied())
            .unwrap_or(key);
        by_record.insert(record, cells(w, e, record));
    }
    let edited = e.edited.borrow();
    let unsaved: Vec<RecordId> = edited
        .keys()
        .copied()
        .filter(|r| !by_record.contains_key(r))
        .collect();
    for record in unsaved {
        let (_, qty) = cells(w, e, record);
        by_record.insert(record, (Arc::from(""), qty));
    }
    let mut out = HashMap::new();
    let mut floats = HashMap::new();
    let bank = w.ext::<crate::spaces::components::surface::Bank>();
    if let Some(bank) = &bank {
        bank.watch(w);
    }
    let mut previews = e.castles.borrow_mut();
    previews
        .retain(|p| w.items.contains_key(&p.owner) && p.cell.as_ref() == w.cell_source(p.owner));
    let (enabled, reduced) = w
        .ext::<crate::store::Placing>()
        .map_or((true, false), |placing| {
            let settings = w.get(placing.workspace.model().settings);
            (settings.shader_effects, settings.reduced_motion)
        });
    let items: Vec<_> = if enabled {
        w.items
            .iter()
            .map(|(&id, it)| (id, it.record, it.size))
            .collect()
    } else {
        Vec::new()
    };
    let mut by_cell = e.feeds.borrow_mut();
    for (item, record, size) in items {
        let appearance = bank.as_ref().and_then(|b| b.applied(w, item));
        let a = appearance.as_deref();
        if a.is_some_and(|a| !a.enabled) {
            continue;
        }
        let floating = a.filter(|_| record.is_some() && w.ext::<floating::ToStage>().is_some());
        if let Some(a) = floating {
            floats.insert(item, floating::Placement::from(a));
        }
        let size = floating.map_or(size, |a| [a.size; 2]);
        let practice = record
            .filter(|_| w.cell_source(item).is_some())
            .and_then(|r| bank.as_ref()?.uid(r));
        let cell = w.cell_source(item).cloned();
        let local = record.and_then(|id| {
            previews
                .iter()
                .rev()
                .find(|p| p.cell == cell && p.target == PreviewTarget::Local(id))
        });
        if a.is_none()
            && practice.is_none()
            && !record.is_some_and(|r| by_record.contains_key(&r))
            && local.is_none()
        {
            continue;
        }
        let feeds = by_cell.entry(cell.clone()).or_default();
        let (demand, scale) = w.item_demand(item);
        if floating.is_some() && demand == lince_wire::Lod::Hidden {
            continue;
        }
        let distant = a.is_some_and(|a| feeds.at_distance(item, a.size * scale, a.min_pixels));
        if distant && a.is_some_and(|a| a.distance == "hide") {
            continue;
        }
        let frozen = reduced
            || a.is_some_and(|a| a.frozen || !a.motion || distant && a.distance == "thumbnail");
        let explicit = a
            .filter(|a| !a.record.is_empty())
            .map(|a| (a.organ.as_str(), a.record.as_str()));
        let reference = explicit.or_else(|| practice.as_deref().map(|uid| ("", uid)));
        if cell.is_none()
            && reference.is_none()
            && let Some(p) = local
        {
            shown |= requested == Some(p.owner);
            out.insert(item, p.want(item, &e.bodies, size, frozen));
            continue;
        }
        let manual = a.and_then(|a| (!a.quantity.is_empty()).then_some(a.quantity.as_str()));
        if explicit.is_none()
            && let Some(local) = a.filter(|v| !v.source.is_empty())
        {
            let inputs = Inputs::new(size, nucleus::shader_effect::gpu_quantity(manual));
            out.insert(
                item,
                (
                    Arc::from(program(&local.source, inputs)),
                    report(record.unwrap_or(0), &local.source),
                    false,
                    frozen,
                ),
            );
            continue;
        }
        let remote;
        let (ext, qty) = if let Some((organ, uid)) = reference {
            if demand == lince_wire::Lod::Hidden {
                continue;
            }
            let Some(value) = feeds.reference(w, item, organ, uid) else {
                continue;
            };
            if let Some(local) = a.filter(|a| a.quantity_only && explicit.is_some()) {
                if !local.source.is_empty() {
                    let inputs = Inputs::new(
                        size,
                        nucleus::shader_effect::gpu_quantity(value.quantity.as_deref()),
                    );
                    out.insert(
                        item,
                        (
                            Arc::from(program(&local.source, inputs)),
                            report(record.unwrap_or(0), &local.source),
                            false,
                            frozen,
                        ),
                    );
                }
                continue;
            }
            let preview = if !organ.is_empty() && explicit.is_some() {
                previews.iter().rev().find(|p|p.cell==cell && matches!(&p.target,PreviewTarget::Organ{organ:o,uid:r} if o.as_ref()==organ && r.as_ref()==uid))
            } else if organ.is_empty() {
                previews.iter().rev().find(|p|p.cell==cell && matches!(&p.target,PreviewTarget::Local(id) if bank.as_ref().and_then(|b|b.uid(*id)).as_deref()==Some(uid)))
            } else {
                None
            };
            if let Some(p) = preview {
                shown |= requested == Some(p.owner);
                out.insert(item, p.want(item, &e.bodies, size, frozen));
                continue;
            }
            remote = value;
            (remote.extension.as_str(), remote.quantity.as_deref())
        } else {
            if cell.is_some() {
                continue;
            }
            let Some((ext, qty)) = record.and_then(|r| by_record.get(&r)) else {
                continue;
            };
            (ext.as_ref(), qty.as_deref())
        };
        let qty = if explicit.is_some() {
            qty
        } else {
            manual.or(qty)
        };
        let inputs = Inputs::new(size, nucleus::shader_effect::gpu_quantity(qty));
        let edit = record
            .and_then(|r| edited.get(&r))
            .filter(|_| cell.is_none() && explicit.is_none());
        let report_id = record.unwrap_or(0);
        if ext.is_empty() {
            if let Some(edit) = edit {
                out.insert(
                    item,
                    (
                        Arc::from(program(&edit.text, inputs)),
                        report(report_id, &edit.text),
                        false,
                        frozen,
                    ),
                );
            }
            continue;
        }
        let Ok(ext) = serde_json::from_str::<nucleus::shader_effect::Extension>(ext) else {
            continue;
        };
        let chosen_id = a
            .map(|v| v.effect_id.as_str())
            .filter(|id| !id.is_empty() && ext.effects.contains_key(*id))
            .unwrap_or(&ext.default_effect);
        let Some(effect) = ext.selected(Some(chosen_id)) else {
            continue;
        };
        let readings = if demand != lince_wire::Lod::Hidden {
            feeds.readings(w, item, record, reference, effect)
        } else {
            Default::default()
        };
        let Ok(numbers) = crate::adapter::spaces::shader::numeric_values(effect, &readings) else {
            continue;
        };
        let inputs = Inputs {
            mapped: effect.inputs.resolve(qty),
            still: frozen,
            ..inputs.with_numeric(&numbers)
        };
        e.next_readings.borrow_mut().insert(item, inputs.mapped);
        let Some(chosen) = choose_effect(effect, qty, inputs, &numbers) else {
            continue;
        };
        let mesh = chosen.placing == Placing::Material;
        let (text, program) = if let Some(edit) =
            edit.filter(|ed| ed.name == chosen.name && chosen_id == ext.default_effect.as_str())
        {
            (
                edit.text.clone(),
                Arc::from(volume::edited(effect, &edit.text, inputs)),
            )
        } else {
            (chosen.text, chosen.program)
        };
        if mesh && let Mode::Mesh(settings) = &effect.mode {
            e.bodies
                .want(item, mesh::Plan::of_effect(settings, &text, inputs));
        }
        out.insert(item, (program, report(report_id, &text), mesh, frozen));
    }
    for feeds in by_cell.values_mut() {
        feeds.finish(w);
    }
    if by_cell.len() > 1 {
        let active: std::collections::HashSet<_> = w
            .items
            .keys()
            .map(|id| w.cell_source(*id).cloned())
            .collect();
        by_cell.retain(|cell, _| active.contains(cell));
    }
    e.floating.sync(w, floats, &mut out);
    e.bodies.sync(w);
    (out, shown)
}

fn changes(shown: &HashMap<ItemId, Want>, wanted: &HashMap<ItemId, Want>) -> Vec<Change> {
    let mut out: Vec<Change> = wanted
        .iter()
        .filter(|(item, w)| shown.get(item) != Some(*w))
        .map(|(item, (program, report, mesh, frozen))| {
            if *frozen {
                Change::Snapshot {
                    item: *item,
                    program: program.clone(),
                    report: *report,
                    mesh: *mesh,
                }
            } else {
                Change::Show {
                    item: *item,
                    program: program.clone(),
                    report: *report,
                    mesh: *mesh,
                }
            }
        })
        .collect();
    out.extend(
        shown
            .keys()
            .filter(|item| !wanted.contains_key(item))
            .map(|item| Change::Hide { item: *item }),
    );
    out.sort_by_key(|c| match c {
        Change::Show { item, .. } | Change::Snapshot { item, .. } | Change::Hide { item } => *item,
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extension(programs: &[(&str, &str)], mode: &str) -> String {
        let programs: serde_json::Map<String, serde_json::Value> = programs
            .iter()
            .map(|(n, p)| (n.to_string(), serde_json::Value::from(*p)))
            .collect();
        serde_json::json!({
            "revision": 1,
            "default_effect": "main",
            "effects": { "main": { "label": "Main", "effect": {
                "version": 1, "mode": { "kind": mode }, "programs": programs,
                "rules": [ { "operator": "less", "value": "0", "program": "low" } ],
                "fallback": "high"
            } } }
        })
        .to_string()
    }

    #[test]
    fn the_rule_the_quantity_matches_picks_the_program_and_the_mode_where_it_goes() {
        let low = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, t, 1.0); }";
        let high = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(1.0); }";
        let ext = extension(&[("low", low), ("high", high)], "surface");
        let i = Inputs::default();
        assert_eq!(
            choose(&ext, Some("-3"), i).map(|c| c.text),
            Some(Arc::from(low))
        );
        assert_eq!(
            choose(&ext, Some("2"), i).map(|c| c.text),
            Some(Arc::from(high)),
            "the fallback"
        );
        assert_eq!(
            choose(&ext, None, i).map(|c| c.placing),
            Some(Placing::Item)
        );
        assert_eq!(choose("{not json", None, i), None);
        let missing = extension(&[("low", low)], "surface");
        assert_eq!(
            choose(&missing, Some("5"), i),
            None,
            "the fallback names no program"
        );
        let mesh = extension(&[("low", low), ("high", high)], "mesh");
        assert_eq!(
            choose(&mesh, None, i).map(|c| c.placing),
            Some(Placing::Material)
        );
        let volume = extension(&[("low", low), ("high", high)], "volume")
            .replace(r#""kind":"volume""#, r#""kind":"volume","density":4.0"#);
        assert!(
            serde_json::from_str::<nucleus::shader_effect::Extension>(&volume).is_ok(),
            "{volume}"
        );
        let chosen = choose(&volume, None, i);
        if volume::shown() {
            assert_eq!(
                chosen.and_then(|c| volume::steps_of(&c.program)),
                Some(32),
                "a volume effect is marked for the Stage's volume mode"
            );
        } else {
            assert_eq!(
                chosen, None,
                "a volume effect waits for the Stage's volume mode"
            );
        }
    }

    #[test]
    fn a_product_program_keeps_its_lines_and_reads_its_inputs_as_constants() {
        let text = "// energy\nfn shade(uv: vec2<f32>, inputs: ShaderInputs) -> vec4<f32> {\n    return vec4<f32>(uv * inputs.size, inputs.time + inputs.quantity, 1.0);\n}";
        let p = program(text, Inputs::new([320.0, 96.0], Some(-2.5)));
        let lines: Vec<&str> = p.lines().collect();
        assert_eq!(lines[0], "// energy");
        assert!(
            lines[1].starts_with("fn lince_record_shade(uv: vec2<f32>, inputs: ShaderInputs)"),
            "{}",
            lines[1]
        );
        assert_eq!(
            lines[2],
            text.lines().nth(2).expect("line 3"),
            "the user's lines keep their numbers"
        );
        assert!(p.contains(INPUTS_STRUCT));
        assert!(p.contains("fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return lince_record_shade(uv, ShaderInputs(vec2<f32>(320.0, 96.0), t,"), "{p}");
        assert!(
            p.contains("-2.5, 1u,"),
            "the quantity and that it is present: {p}"
        );
        let subset = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(1.0); }";
        assert_eq!(program(subset, Inputs::default()), subset);
        assert_eq!(float(f32::NAN), "0.0");
        assert_eq!(float(3.0), "3.0");
    }

    #[test]
    fn readings_travel_in_a_line_only_where_the_stage_takes_them() {
        let text = "fn shade(uv: vec2<f32>, inputs: ShaderInputs) -> vec4<f32> { return vec4<f32>(inputs.numeric0.x); }";
        let plain = Inputs::new([320.0, 96.0], None);
        let mut bound = plain;
        (bound.numeric[0], bound.numeric_present[0]) = (4.0, 1);
        if !lince_wire::effect_inputs::enabled() {
            assert_eq!(bound.readings(), None);
            assert_eq!(program(text, bound), program(text, plain));
            assert!(program(text, bound).contains(NO_READINGS));
        }
        let readings =
            lince_wire::effect_inputs::EffectInputs::new(bound.numeric, bound.numeric_present);
        let marked = with_readings("x".into(), Some(readings));
        assert_eq!(
            lince_wire::effect_inputs::split(&marked),
            (std::borrow::Cow::Borrowed("x"), Some(readings))
        );
        assert_eq!(with_readings("x".into(), None), "x");
        assert!(takes_readings(
            "fn shade(uv: vec2<f32>, t: f32, a: vec4<f32>, b: vec4<f32>, c: vec4<u32>, d: vec4<u32>) -> vec4<f32> {"
        ));
        assert!(!takes_readings(text));
        let with = format!(
            "fn shade(uv: vec2<f32>, t: f32{READINGS_PARAMS}) -> vec4<f32> {{ return vec4<f32>(lince_n0.x); }}"
        );
        assert!(takes_readings(&with));
        let checked =
            lince_world::effect::inputs::check(&with, lince_world::effect::EffectMode::Flat)
                .expect("the form with readings checks");
        assert!(checked.takes_inputs);
    }

    #[test]
    fn items_showing_an_effect_record_get_its_program_and_follow_its_quantity() {
        use lince_content::bus::{Body, Envelope, FieldCatalogue, Patch, Row, Snapshot, Value};
        use lince_content::harness::{StageDouble, headless_content};
        let low = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, t, 1.0); }";
        let high = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(1.0); }";
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().expect("fonts"))
            .expect("content");
        let mut d = StageDouble::new(c, block, [800.0, 480.0]);
        let catalogue: Vec<(&str, u32)> = crate::fields::FIELDS
            .iter()
            .map(|(id, name)| (*name, *id))
            .collect();
        d.w().schema = FieldCatalogue::new(&catalogue);
        let sent: Rc<RefCell<Vec<Change>>> = Rc::default();
        let s = sent.clone();
        install(d.w(), Rc::new(move |c| s.borrow_mut().extend(c)));
        let sub = d.w().ext::<Installed>().expect("installed").sub;
        d.w().add_item(1, "Card", Rc::new(|_: &mut World, _, _| {}));
        d.w().items.get_mut(&1).expect("the card").record = Some(7);
        d.place(
            1,
            [0.0, 0.0],
            [320.0, 96.0],
            lince_content::vocab::Lod::Live,
        );
        let (ext, qty) = (
            crate::fields::id("extension").expect("extension"),
            crate::fields::QUANTITY,
        );
        let row = Row {
            key: 7,
            record: 7,
            rev: 1,
            values: smallvec::smallvec![
                (qty, Value::Float(-3.0)),
                (
                    ext,
                    Value::Text(extension(&[("low", low), ("high", high)], "surface").into())
                )
            ],
        };
        d.c.bus.push_back(Envelope {
            stamp: 1,
            body: Body::Snapshot(Box::new(Snapshot {
                sub,
                rev: 1,
                total: 1,
                keys: Arc::from(vec![7u64]),
                window: 0..1,
                rows: Arc::from(vec![row]),
            })),
        });
        d.pump();
        assert_eq!(
            sent.borrow().as_slice(),
            [Change::Show {
                item: 1,
                program: Arc::from(low),
                report: report(7, low),
                mesh: false
            }],
            "the rule a quantity of −3 matches"
        );
        d.w().store_patch(&Patch {
            record: 7,
            rev: 2,
            field: qty,
            value: Value::Float(2.0),
        });
        d.pump();
        assert_eq!(
            sent.borrow().last(),
            Some(&Change::Show {
                item: 1,
                program: Arc::from(high),
                report: report(7, high),
                mesh: false
            }),
            "the fallback for 2"
        );
        d.c.bus.push_back(Envelope {
            stamp: 2,
            body: Body::Snapshot(Box::new(Snapshot {
                sub,
                rev: 2,
                total: 0,
                keys: Arc::from(Vec::<u64>::new()),
                window: 0..0,
                rows: Arc::from(Vec::<Row>::new()),
            })),
        });
        d.pump();
        assert_eq!(
            sent.borrow().last(),
            Some(&Change::Hide { item: 1 }),
            "the Record has no effect any more"
        );
    }

    #[test]
    fn the_products_programs_pass_the_subsets_check() {
        for (name, text) in [
            ("energy", nucleus::shader_effect::ENERGY),
            ("calm", nucleus::shader_effect::CALM),
            ("ripple", nucleus::shader_effect::RIPPLE),
            ("reward", nucleus::shader_effect::REWARD),
        ] {
            let p = program(text, Inputs::new([320.0, 96.0], Some(1.0)));
            if let Err(found) =
                lince_world::effect::check(&p, lince_world::effect::EffectMode::Flat)
            {
                panic!("{name}: {found:?}\n{p}");
            }
        }
    }
}
