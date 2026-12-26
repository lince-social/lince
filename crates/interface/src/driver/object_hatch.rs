mod pulse;
use crate::store::{ComponentKinds, Entry};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
use serde::{Deserialize, Serialize};
mod fragment;
use std::{rc::Rc, sync::Arc};
const KIND: &str = "laboratory.object_hatch";
const KEY: &str = "object_hatch.definition.v1";
pub(crate) const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Editable hatch",
    description: "Place a reusable hatch with editable dimensions, a source link and typed actions.",
    size: [640., 1000.],
    group: StoreGroup::Castles,
};
pub(crate) const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "object_hatch.seeded",
    seed_ops: |_, _| Vec::new(),
};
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
    let data: Config = settings
        .iter()
        .find_map(|(k, v)| {
            if k.as_ref() == KEY
                && let Value::Text(s) = v
            {
                serde_json::from_str(s).ok()
            } else {
                None
            }
        })
        .unwrap_or_default();
    let scope = w.kept_scope(item);
    let cfg = w.within(scope, |w| w.signal(data));
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w, _| {
            w.peek(cfg)
                .and_then(|c| serde_json::to_string(&c).ok())
                .map(|s| vec![(KEY.into(), Value::Text(s.into()))])
                .unwrap_or_default()
        }),
    );
    w.add_item(
        item,
        title,
        Rc::new(move |w, item, parent| {
            let panel = look::castle_frame(w, parent, "");
            let row = look::row(w, panel, look::COLUMN_GAP);
            let h = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::TITLE, look::INK),
                "Editable hatch",
            );
            w.rows.handlers.entry(h).or_default().drag = true;
            let remove = look::button(w, row, "Remove", move |w| {
                w.remove(&[item]);
                crate::store::forget(w, &[item]);
            });
            look::bind_action_style(w, remove, look::ActionStyle::Destructive, |_| false);
            let body = look::form_body(w, panel);
            controls(w, body, cfg);
        }),
    );
    true
}

use lince_content::{
    rows::NodeKind,
    style::{Visual, rgba},
};
use lince_world::{
    gpu::Vertex,
    mesh::{MeshData, unit_box},
};
const TEMPLATE: &str = "oa.hatch.v1";
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
struct Config {
    source: String,
    width_mm: f64,
    height_mm: f64,
    rail_mm: f64,
    #[serde(default)]
    fragment: fragment::Fragment,
    #[serde(default)]
    pulse: pulse::Pulse,
    open: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            source: TEMPLATE.into(),
            width_mm: 600.,
            height_mm: 800.,
            rail_mm: 40.,
            fragment: Default::default(),
            pulse: Default::default(),
            open: false,
        }
    }
}
impl Config {
    fn mesh(&self) -> Result<MeshData, String> {
        let (w, h, r) = (self.width_mm, self.height_mm, self.rail_mm);
        if ![w, h, r]
            .iter()
            .all(|n| n.is_finite() && *n > 0. && *n <= 100_000.)
            || 2. * r >= w.min(h)
        {
            return Err("Hatch width/height must exceed two positive frame rails, in mm.".into());
        }
        let mut vertices = Vec::<Vertex>::new();
        let mut indices = Vec::<u32>::new();
        let cube = unit_box();
        for (x, y, sx, sy) in [
            (0., (h - r) / 2., w, r),
            (0., (r - h) / 2., w, r),
            ((r - w) / 2., 0., r, h - 2. * r),
            ((w - r) / 2., 0., r, h - 2. * r),
        ] {
            let base = vertices.len() as u32;
            for mut v in cube.vertices.iter().copied() {
                v.pos = [
                    (x + f64::from(v.pos[0]) * sx) as f32 * 0.001,
                    (y + f64::from(v.pos[1]) * sy) as f32 * 0.001,
                    v.pos[2] * 0.025,
                ];
                vertices.push(v);
            }
            indices.extend(cube.indices.iter().map(|i| base + *i));
        }
        Ok(MeshData::single(vertices, indices))
    }
}
fn numeric(w: &mut World, p: NodeIdx, name: &str, n: f64) -> NodeIdx {
    look::field(w, p, name, &n.to_string(), 24)
}
fn controls(w: &mut World, p: NodeIdx, cfg: Signal<Config>) {
    let c = w.get(cfg);
    fragment::controls(w, p, cfg);
    let dimensions = look::wrap_row(w, p);
    let [width, height, rail] = [
        ("Width (mm)", c.width_mm),
        ("Height (mm)", c.height_mm),
        ("Frame rail (mm)", c.rail_mm),
    ]
    .map(|(name, n)| {
        let cell = look::form_column(w, dimensions, 134.);
        numeric(w, cell, name, n)
    });
    let row = look::wrap_row(w, p);
    let status = w.signal(Arc::<str>::from(
        "Editable controls • Width, Height and Frame rail (mm) • Action Open/Close (boolean).",
    ));
    look::button(w, row, "Make unique", move |w| {
        let mut c = w.get(cfg);
        c.source = format!("hatch.{}", Pid::generate());
        w.set(cfg, c);
    });
    let publish = look::button(w, row, "Publish dimensions", move |w| {
        let result = (|| {
            let mut c = w.get(cfg);
            for (control, out, label) in [
                (width, &mut c.width_mm, "width"),
                (height, &mut c.height_mm, "height"),
                (rail, &mut c.rail_mm, "frame rail"),
            ] {
                *out = look::field_text(w, control)
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| format!("Broken parameter {label}: enter millimetres."))?;
            }
            let mesh = c.mesh()?;
            if c.source == TEMPLATE {
                c.source = format!("hatch.{}", Pid::generate());
            }
            w.set(cfg, c);
            Ok::<_, String>(format!("Published {} triangles.", mesh.indices.len() / 3))
        })();
        w.set(status, result.unwrap_or_else(|e| e).into());
    });
    look::bind_action_style(w, publish, look::ActionStyle::Primary, |_| false);
    look::button(w, row, "Open or close hatch", move |w| {
        let mut c = w.get(cfg);
        c.open = !c.open;
        w.set(cfg, c);
    });
    look::value_label(
        w,
        p,
        LayoutStyle::default(),
        look::BODY,
        look::INK,
        "Hatch source",
        move |w| {
            let c = w.get(cfg);
            format!(
                "Source {} · {:.1} × {:.1} mm · {}",
                c.source,
                c.width_mm,
                c.height_mm,
                if c.open { "open" } else { "closed" }
            )
            .into()
        },
    );
    pulse::controls(w, p, cfg);
    let preview = look::column(w, p, 0.);
    look::keyed(
        w,
        preview,
        move |w| vec![w.get(cfg)],
        |w, p, c| {
            let scale = 220. / c.height_mm.max(c.width_mm).max(1.);
            w.node(
                p,
                NodeKind::Box,
                LayoutStyle::default()
                    .fixed((scale * c.width_mm) as f32, (scale * c.height_mm) as f32),
                Visual {
                    border: (scale * c.rail_mm) as f32,
                    border_colour: look::ACCENT,
                    fill: if c.open { 0 } else { rgba(104, 114, 124, 255) },
                    ..Visual::NONE
                },
            )
        },
    );
    look::value_label(
        w,
        p,
        LayoutStyle::default(),
        look::SMALL,
        look::MUTED,
        "Hatch status",
        move |w| w.get(status),
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hatch_uses_four_rails_and_rejects_an_invalid_profile() {
        let mut recipe = Config::default();
        assert_eq!(
            recipe.mesh().unwrap().indices.len(),
            unit_box().indices.len() * 4
        );
        recipe.width_mm = recipe.rail_mm;
        assert!(recipe.mesh().is_err());
    }
}
