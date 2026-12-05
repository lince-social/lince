//! Surface control picking on the model's existing orthographic picture, through its full-detail BVH.
use crate::{measured_registration::evaluate, model_picture};
use lince_content::{
    image::{ImageFit, ImageKey},
    reactive::RtExt,
    style::{LayoutStyle, Visual},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_world::{
    math::Vec3,
    model::{ModelAsset, import_file},
};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    sync::Arc,
};
const KIND: &str = "place.model-surface-controls";
pub(crate) const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: KIND,
    name: "Pick model control points",
    description: "Pair surface points on a model with measured targets, including independent checks.",
    size: [760., 880.],
    group: lince_workspace::model::StoreGroup::Castles,
};
pub(crate) const COMPONENTS: crate::store::ComponentKinds = crate::store::ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    seeded: "seeded.model-surface-controls",
    starting: |_| vec![],
    seed_ops: |_, _| vec![],
    forget: |_, _| {},
    declare,
};
fn pick(model: &ModelAsset, uv: [f32; 2]) -> Option<Vec3> {
    let (lo, hi) = model_picture::bounds(model)?;
    let (min, max) = model.collider.bounds()?;
    if uv.iter().any(|n| !(0.0..=1.).contains(n)) {
        return None;
    }
    let margin = (max.z - min.z).max(1.);
    let p = Vec3::new(
        lo[0] + uv[0] * (hi[0] - lo[0]),
        lo[1] + uv[1] * (hi[1] - lo[1]),
        max.z + margin,
    );
    model
        .collider
        .ray(p, -Vec3::Z, 3. * margin)
        .map(|(dist, _)| p - Vec3::Z * dist)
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
    let input = settings
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(t) if &**k == "measured.picks" => {
                serde_json::from_str::<[String; 6]>(t).ok()
            }
            _ => None,
        })
        .unwrap_or_else(|| {
            [
                "".into(),
                "Measured frame".into(),
                "".into(),
                "".into(),
                "estimate".into(),
                "".into(),
            ]
        });
    let state = Rc::new(RefCell::new(input));
    let saved = state.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            vec![(
                Text::from("measured.picks"),
                Value::Text(Text::from(
                    serde_json::to_string(&*saved.borrow())
                        .unwrap_or_default()
                        .as_str(),
                )),
            )]
        }),
    );
    let caption = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let body = look::castle_frame(w, root, &caption);
            let s = state.borrow();
            let path = look::field(w, body, "Local glTF/GLB path", &s[0], 1024);
            let frame = look::field(w, body, "Physical frame", &s[1], 120);
            let pairs = look::field(w, body, "Fit pairs", &s[2], 8192);
            let checks = look::field(w, body, "Independent pairs", &s[3], 8192);
            let scale = look::field(w, body, "Metres per unit or estimate", &s[4], 80);
            let target = look::field(
                w,
                body,
                "Measured target X Y Z and sigma (metres)",
                "0 0 0 0.01",
                160,
            );
            let status = w.signal(Arc::<str>::from(&*s[5]));
            drop(s);
            let current = w.signal(None::<ImageKey>);
            let held = Rc::new(RefCell::new(None::<(String, ModelAsset, [f32; 2])>));
            let selected = Rc::new(Cell::new(None::<[f32; 3]>));
            let epoch = Rc::new(Cell::new(0u64));
            {
                let held = held.clone();
                let selected = selected.clone();
                let epoch = epoch.clone();
                look::button(w, body, "Load model surface", move |w| {
                    let name = look::field_text(w, path);
                    let serial = epoch.get().wrapping_add(1);
                    epoch.set(serial);
                    selected.set(None);
                    held.borrow_mut().take();
                    w.set(current, None);
                    let held = held.clone();
                    let epoch = epoch.clone();
                    w.job(
                        move || -> Result<_, String> {
                            let m = import_file(Path::new(&name)).map_err(|e| e.to_string())?;
                            let (a, b) = model_picture::bounds(&m).ok_or("No visible footprint")?;
                            let dims = [b[0] - a[0], b[1] - a[1]];
                            let size =
                                dims.map(|d| (d * 240. / dims[0].max(dims[1])).max(1.).round());
                            let png = model_picture::draw(&m, 240.)?;
                            Ok((name, m, size, png))
                        },
                        move |w, loaded| {
                            if !w.rt.signal_alive(current.id) || epoch.get() != serial {
                                return;
                            }
                            match loaded {
                                Ok((name, m, size, png)) => {
                                    let key = w.image_from_bytes(png);
                                    *held.borrow_mut() = Some((name, m, size));
                                    w.set(current, Some(key));
                                    w.set(status, Arc::from("Press a visible surface point."));
                                }
                                Err(e) => {
                                    w.set(status, Arc::from(e));
                                }
                            }
                        },
                    );
                });
            }
            {
                let held = held.clone();
                let selected = selected.clone();
                look::keyed(
                    w,
                    body,
                    move |w| w.get(current).into_iter().collect(),
                    move |w, parent, key| {
                        let size = held.borrow().as_ref().map_or([240., 240.], |t| t.2);
                        let node = w.image(
                            parent,
                            LayoutStyle::default().fixed(size[0], size[1]),
                            Visual::NONE,
                            *key,
                            ImageFit::Fill,
                        );
                        let held = held.clone();
                        let selected = selected.clone();
                        w.rows.handlers.entry(node).or_default().press =
                            Some(Rc::new(move |w, _, at, _, _| {
                                let hit = held.borrow().as_ref().and_then(|(_, model, _)| {
                                    pick(model, [at[0] / size[0], at[1] / size[1]])
                                });
                                selected.set(hit.map(|p| p.to_array()));
                                w.set(
                                    status,
                                    Arc::from(hit.map_or_else(
                                        || "No surface under this point.".into(),
                                        |p| format!("Picked local XYZ {:?}", p.to_array()),
                                    )),
                                );
                            }));
                        node
                    },
                );
            }
            let row = look::wrap_row(w, body);
            for (label, dst) in [
                ("Add fit control", pairs),
                ("Add independent check", checks),
            ] {
                let selected = selected.clone();
                let held = held.clone();
                look::button(w, row, label, move |w| {
                    let Some([x, y, z]) = selected.get() else {
                        w.set(status, Arc::from("Pick a visible surface first."));
                        return;
                    };
                    if held
                        .borrow()
                        .as_ref()
                        .is_none_or(|t| t.0 != look::field_text(w, path))
                    {
                        w.set(status, Arc::from("Reload the selected source model."));
                        return;
                    }
                    let target = look::field_text(w, target);
                    let text = format!("{x} {y} {z} {target}");
                    if crate::measured_registration::pairs(&text).is_err() {
                        w.set(status, Arc::from("Enter target X Y Z and its uncertainty."));
                        return;
                    }
                    let mut content = look::field_text(w, dst);
                    if !content.trim().is_empty() {
                        content.push_str("; ")
                    }
                    content.push_str(&text);
                    w.set_field_text(dst, &content);
                    selected.set(None);
                });
            }
            let state = state.clone();
            look::button(w, row, "Register picked model", move |w| {
                let fields = [path, frame, pairs, checks, scale].map(|f| look::field_text(w, f));
                match evaluate("", &fields) {
                    Ok((_, report)) => {
                        let [a, b, c, d, e] = fields;
                        *state.borrow_mut() = [a, b, c, d, e, report.clone()];
                        w.set(status, Arc::from(report));
                    }
                    Err(e) => {
                        w.set(status, Arc::from(e));
                    }
                }
            });
            look::status(w, body, "Control pick and fit", move |w| w.get(status));
        }),
    );
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picked_point_is_on_the_visible_model() {
        let m =
            lince_world::model::import(include_bytes!("../fixtures/showoff.glb"), None).unwrap();
        let p = pick(&m, [0.5, 0.5]).unwrap();
        assert!(m.collider.nearest(p, 0.001).is_some());
        assert!(pick(&m, [-0.1, 0.5]).is_none());
    }
}
