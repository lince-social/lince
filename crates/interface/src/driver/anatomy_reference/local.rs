//! The placement holds a content address. The reference, licence and private
//! annotation text live in the local journal chunk store, outside the context projection.
mod segments;

use super::super::spatial_sample::{Scene, cube};
use super::{Reference, Target, Vec3, View, anatomy, bent, fixture};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use lince_journal::model::{Chunks, DirChunks};
use lince_scene::{Text, Value};
use lince_wire::scale::{ScaleMesh, ScaleView};
use lince_world::{
    math::{DVec3, Quat},
    mesh::vertex,
    world::Pose,
};
use segments::bodyparts;
use std::{
    io::Read,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};

pub(crate) const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: "laboratory.local_anatomy",
    name: "Annotated arm reference",
    description: "Pin the BodyParts3D left arm or a local pack, pose it and recover private notes.",
    size: [740., 780.],
    group: lince_workspace::model::StoreGroup::Castles,
};
const KEY: &str = "anatomy.local.revision";
pub(crate) const COMPONENTS: crate::store::ComponentKinds = crate::store::ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    seeded: "seeded.local_anatomy",
    starting: |_| vec![],
    seed_ops: |_, _| vec![],
    forget: |_, _| {},
    declare: |w, item, kind, title, settings, pid, _| {
        if kind != ENTRY.kind {
            return false;
        }
        let initial = settings
            .iter()
            .find_map(|(k, v)| match v {
                Value::Text(t) if k.as_ref() == KEY => Some(t.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let scope = w.kept_scope(item);
        let head = w.within(scope, |w| w.signal(initial));
        crate::saving::watch(
            w,
            item,
            pid,
            settings,
            Rc::new(move |w, _| {
                w.peek(head)
                    .filter(|v| !v.is_empty())
                    .map(|v| vec![(KEY.into(), Value::Text(v))])
                    .unwrap_or_default()
            }),
        );
        let title_text = title.to_owned();
        w.add_item(
            item,
            title,
            Rc::new(move |w, _, root| {
                let body = look::castle_frame(w, root, &title_text);
                if !w.is_inert(item) {
                    panel(w, body, head);
                }
            }),
        );
        true
    },
};

struct Library(PathBuf);
pub(crate) fn install(w: &mut World, data: &Path) {
    w.set_ext(Rc::new(Library(data.join("arm-reference").join("chunks"))));
}
static STORE: Mutex<()> = Mutex::new(());
#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    source: String,
    #[serde(default)]
    source_blake3: String,
    attribution: String,
    pack: String,
    notes: String,
}
struct Answer {
    head: Text,
    report: Text,
    picture: Option<Arc<ScaleView>>,
}
const SIZE: [u32; 2] = [600, 290];
type Head = lince_content::reactive::Signal<Text>;

fn panel(w: &mut World, body: NodeIdx, head: Head) {
    let Some(dir) = w.ext::<Library>() else {
        return;
    };
    let path = look::field(
        w,
        body,
        "Local lince-anatomy 1 or arm segments JSON file",
        "",
        4096,
    );
    let credit = look::field(w, body, "Atlas source and attribution", "", 1024);
    let name = look::field(
        w,
        body,
        "Structure ID, name or point [x,y,z] in m",
        "Biceps brachii",
        256,
    );
    let bend = look::field(w, body, "Elbow angle in degrees", "45", 12);
    let note = look::field(w, body, "Private note", "", anatomy::MAX_NOTE);
    let status = w.signal(Text::from(
        "Pin the BodyParts3D left arm or a local pack, or reopen the saved revision.",
    ));
    let picture = w.signal(None::<Arc<ScaleView>>);
    let busy = w.signal(false);
    let row = look::wrap_row(w, body);
    look::button(w, row, "Segments format", move |w| {
        w.set(status, segments::HELP.into());
    });
    look::button(w, row, "BodyParts3D labels", move |w| {
        w.set(status, bodyparts::names().unwrap_or_else(|e| e).into());
    });
    for action in [
        "Pin BodyParts3D arm",
        "Pin local pack",
        "Convert and pin segments",
        "Side",
        "Top",
        "Mesh side",
        "Mesh top",
        "Add private note",
        "Hide detail",
        "Reopen",
        "Fiote context",
    ] {
        let dir = dir.0.clone();
        look::button(w, row, action, move |w| {
            if w.get(busy) {
                return;
            }
            let current = w.get(head);
            let args = [path, credit, name, bend, note].map(|f| look::field_text(w, f));
            let dir = dir.clone();
            w.set(busy, true);
            w.job(
                move || run(&dir, current, action, args),
                move |w, result| {
                    if w.peek(busy).is_none() {
                        return;
                    }
                    w.set(busy, false);
                    match result {
                        Ok(done) => {
                            w.set(head, done.head);
                            w.set(picture, done.picture);
                            w.set(status, done.report);
                            if action == "Add private note" {
                                w.set_field_text(note, "");
                            } else if action == "Pin BodyParts3D arm"
                                && look::field_text(w, name) == super::STRUCTURE
                            {
                                w.set_field_text(name, bodyparts::DEFAULT);
                            }
                        }
                        Err(e) => w.set(status, e.into()),
                    }
                },
            );
        });
    }
    look::status(w, body, "Reference", move |w| w.get(status));
    look::keyed(
        w,
        body,
        move |w| w.get(picture).map(|_| ()).into_iter().collect(),
        move |w, parent, _| {
            let layer = w.scale_layer(parent, SIZE);
            w.effect(move |w| {
                if let Some(v) = w.get(picture) {
                    w.update_scale_view(layer, v)
                }
            });
            layer
        },
    );
}

fn run(
    dir: &Path,
    current: Text,
    action: &str,
    [path, credit, name, degrees, note]: [String; 5],
) -> Result<Answer, String> {
    let err = |e: std::io::Error| e.to_string();
    let _lock = STORE.lock().map_err(|_| "Reference store unavailable")?;
    let mut chunks = DirChunks::open(dir).map_err(err)?;
    let pin = matches!(
        action,
        "Pin local pack" | "Convert and pin segments" | "Pin BodyParts3D arm"
    );
    if pin && !current.is_empty() {
        return Err("Use another placement for a different reference.".into());
    }
    let mut saved: Saved = if action == "Pin BodyParts3D arm" {
        bodyparts::pin()?
    } else if pin {
        if credit.trim().is_empty() {
            return Err("State the source, revision and attribution.".into());
        }
        let file = crate::place_form::path(&path);
        if !std::fs::metadata(&file).map_err(err)?.is_file() {
            return Err("Choose a regular local file.".into());
        }
        let mut pack = String::new();
        std::fs::File::open(file)
            .map_err(err)?
            .take(anatomy::MAX_TEXT as u64 + 1)
            .read_to_string(&mut pack)
            .map_err(err)?;
        if pack.len() > anatomy::MAX_TEXT {
            return Err("The source exceeds the 4 MiB reference limit.".into());
        }
        let source_blake3 = blake3::hash(pack.as_bytes()).to_hex().to_string();
        if action == "Convert and pin segments" {
            pack = segments::convert(&pack, &credit, &source_blake3)?;
        }
        Saved {
            source: path,
            source_blake3,
            attribution: credit,
            pack,
            notes: anatomy::annotations_text(&[]),
        }
    } else {
        let hash = blake3::Hash::from_hex(current.as_ref()).map_err(|_| "Pin a pack first.")?;
        let raw = chunks.get(hash.as_bytes()).map_err(err)?;
        if blake3::hash(&raw) != hash {
            return Err("Damaged reference chunk".into());
        }
        serde_json::from_slice(&raw).map_err(|e| e.to_string())?
    };
    let mut reference = Reference::open(&saved.pack).map_err(|e| e.to_string())?;
    let rig = fixture::rig();
    for region in ["upper-arm", "forearm"] {
        if !reference
            .header
            .regions
            .iter()
            .any(|r| r.name == region && r.covered)
        {
            return Err(format!("Reference does not cover {region}"));
        }
    }
    if reference.header.rights.trim().is_empty()
        || reference
            .header
            .structures
            .iter()
            .any(|s| s.controls.iter().any(|id| rig.find(id).is_none()))
    {
        return Err("Missing rights or unknown rig control.".into());
    }
    let angle = degrees
        .parse::<f32>()
        .ok()
        .filter(|v| (0.0..=150.).contains(v))
        .ok_or("Use a bend from 0 to 150 degrees.")?;
    let pose = bent(&rig, angle);
    reference.restore(anatomy::read_annotations(&saved.notes).map_err(|e| e.to_string())?);
    let name = if saved.source == bodyparts::SOURCE && name == super::STRUCTURE {
        bodyparts::DEFAULT.to_owned()
    } else {
        name
    };
    let view = if matches!(action, "Top" | "Mesh top") {
        View::Top
    } else {
        View::Side
    };
    let mut scene = Scene::default();
    let mut indices = reference.header.structures.len() * 336;
    let mut lines = vec![format!(
        "{} v{} · {} · {} · detail {}",
        reference.header.id,
        reference.header.version,
        saved.attribution,
        reference.header.rights,
        reference.header.detail.short()
    )];
    if !saved.source_blake3.is_empty() {
        lines.push(format!("Source BLAKE3 · {}", saved.source_blake3));
    }
    if saved.source == bodyparts::SOURCE {
        lines.push(saved.source.clone());
    }
    if action != "Hide detail" {
        reference.show().map_err(|e| e.to_string())?;
        let target = if name.starts_with('[') {
            let p: [f32; 3] = serde_json::from_str(&name).map_err(|e| e.to_string())?;
            let p = Vec3::from_array(p);
            lines.push(format!(
                "{:?}",
                reference
                    .correspond(&rig, &pose, p)
                    .map_err(|e| e.to_string())?
            ));
            Target::Point(p)
        } else {
            Target::Structure(name.clone())
        };
        if action == "Add private note" {
            if note.is_empty() {
                return Err("Write a note first.".into());
            }
            reference
                .annotate(&rig, &pose, &target, None, &note, true)
                .map_err(|e| e.to_string())?;
            saved.notes = anatomy::annotations_text(reference.annotations());
            if saved.notes.len() > anatomy::MAX_TEXT {
                return Err("Notes exceed the 4 MiB reference limit.".into());
            }
        }
        let selected = reference.find(&name);
        if let Some(s) = selected {
            let at = reference
                .locate(&rig, &pose, view, &name)
                .map_err(|e| e.to_string())?;
            let front = reference
                .pick(&rig, &pose, view, at.middle)
                .map_err(|e| e.to_string())?
                .map(|p| p.front);
            lines.push(format!(
                "{} · {} · {} · controls {:?} · front capsule {front:?}",
                view.name(),
                s.id,
                s.name,
                s.controls
            ));
        } else if matches!(target, Target::Structure(_)) {
            lines.push("Structure missing from the pack.".into());
        }
        if matches!(action, "Mesh side" | "Mesh top") {
            indices = bodyparts::show(
                &saved,
                &rig,
                &pose,
                selected.map(|s| s.id.as_str()),
                &mut scene,
            )?;
            lines.push(
                "Registered source surfaces · picking and anchors use the fitted capsules.".into(),
            );
        } else {
            for (id, a, b, r) in reference.posed(&rig, &pose).map_err(|e| e.to_string())? {
                let tint = if selected.is_some_and(|s| s.id == id) {
                    0xff73c7fa
                } else {
                    0x89d8ad83
                };
                capsule(&mut scene, a, b, r, tint);
            }
        }
    }
    if action == "Fiote context" {
        lines = reference.context(false);
    } else {
        for a in reference.annotations() {
            let at = reference.place(&rig, &pose, a).map_err(|e| e.to_string())?;
            scene.add(cube(), at.as_dvec3().to_array(), [0.012; 3], 0xff52dd79);
            lines.push(format!(
                "{:?} · {} · {} · {}",
                reference.recover(&rig, a),
                a.joint,
                super::point(at),
                a.note
            ));
        }
    }
    if indices + reference.annotations().len() * 36 > 131072 {
        return Err("Choose a smaller reference region for the preview.".into());
    }
    let head = if pin || action == "Add private note" {
        let raw = serde_json::to_vec(&saved).map_err(|e| e.to_string())?;
        let hash = blake3::hash(&raw);
        chunks.put(hash.as_bytes(), &raw).map_err(err)?;
        chunks.sync().map_err(err)?;
        Text::from(hash.to_hex().as_str())
    } else {
        current
    };
    let eye = match view {
        View::Side => [0.25, 0., 1.1],
        View::Top => [0.25, 1.1, 0.],
    };
    let picture = (action != "Fiote context").then(|| scene.view(SIZE, eye, [0.25, 0., 0.], 0.78));
    Ok(Answer {
        head,
        report: lines.join("\n").into(),
        picture,
    })
}

/// Tessellate the same joint-local capsule used for picking.
fn capsule(scene: &mut Scene, a: Vec3, b: Vec3, r: f32, tint: u32) {
    let axis = b - a;
    let z = if axis.length_squared() > 0. {
        axis.normalize_or_zero()
    } else {
        Vec3::Z
    };
    let x = if z.z.abs() < 0.9 { Vec3::Z } else { Vec3::Y }
        .cross(z)
        .normalize_or_zero();
    let mut v = Vec::new();
    let mut ix = Vec::new();
    for ring in 0..8u32 {
        let angle = (if ring < 4 {
            ring as f32 - 3.
        } else {
            ring as f32 - 4.
        }) * std::f32::consts::FRAC_PI_6;
        let (s, c) = angle.sin_cos();
        for j in 0..8u32 {
            let (u, t) = (j as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
            let n = Vec3::new(t * c, u * c, s);
            let p = n * r + Vec3::Z * if ring < 4 { 0. } else { axis.length() };
            v.push(vertex(p, n, [0.; 2], [1.; 4]));
            if ring > 0 {
                let i = (ring - 1) * 8 + j;
                let k = (ring - 1) * 8 + (j + 1) % 8;
                ix.extend([i, k, k + 8, i, k + 8, i + 8]);
            }
        }
    }
    scene.place(
        Arc::new(ScaleMesh {
            vertices: v.into(),
            indices: ix.into(),
        }),
        Pose {
            pos: DVec3::from_array(a.as_dvec3().to_array()),
            rot: Quat::from_basis(x, z.cross(x), z),
            scale: Vec3::splat(1.),
        },
        tint,
    );
}
