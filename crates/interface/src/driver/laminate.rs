use crate::{
    lab_form,
    store::{ComponentKinds, Entry},
};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "workspace.laminate",
    name: "Laminate layup",
    description: "Laminate layup",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.laminate.seeded",
    seed_ops: |_, _| vec![],
};
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != ENTRY.kind {
        return false;
    }
    lab_form::open(w, item, title, settings, pid, &FORM);
    true
}
use lince_world::laminate::{Ply, generate};
const BASE: &str = "100 50\n2\nskin:CFRP:0.25:0 core:GFRP:1.5:90 backing:CFRP:0.25:0";
fn describe(text: &str) -> Result<String, String> {
    use std::fmt::Write;
    let mut fields = text.lines();
    let mut size = fields.next().ok_or("missing footprint")?.split_whitespace();
    let num = |v: &str| {
        v.parse::<f64>()
            .map_err(|_| "expected a number".to_string())
    };
    let side = [
        num(size.next().ok_or("length missing")?)?,
        num(size.next().ok_or("width missing")?)?,
    ];
    if size.next().is_some() {
        return Err("expected length and width".into());
    }
    let repeats = fields
        .next()
        .ok_or("missing repeat count")?
        .parse()
        .map_err(|_| "invalid repeat count")?;
    let plies = fields
        .next()
        .ok_or("missing layup")?
        .split_whitespace()
        .map(|row| {
            let parts = row.split(':').collect::<Vec<_>>();
            let [key, material, h, angle] = parts.as_slice() else {
                return Err("expected key:material:thickness:angle".into());
            };
            Ok(Ply {
                key: key.to_string(),
                material: material.to_string(),
                thickness_mm: num(h)?,
                angle_deg: num(angle)?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let stack = generate(side, repeats, &plies)?;
    let z = stack.last().ok_or("empty stack")?.corners[6][2];
    let mut report = format!(
        "{} × {} × {} mm · {} generated plies",
        side[0],
        side[1],
        z,
        stack.len()
    );
    for l in stack.iter().take(96) {
        write!(
            report,
            "\n{} / {} · {} · z {}–{} mm · {}°",
            l.repeat + 1,
            l.source.key,
            l.source.material,
            l.corners[0][2],
            l.corners[6][2],
            l.source.angle_deg
        )
        .unwrap();
    }
    if stack.len() > 96 {
        report.push_str("\nFirst 96 plies shown.");
    }
    Ok(report)
}
const FORM: lab_form::Form = lab_form::Form {
    initial: BASE,
    fields: &[
        ("Length and width (mm)", "100 50"),
        ("Repeated stacks", "2"),
        (
            "Plies (key:material:mm:degrees)",
            "skin:CFRP:0.25:0 core:GFRP:1.5:90 backing:CFRP:0.25:0",
        ),
    ],
    actions: &["Regenerate layup"],
    describe,
    edit: |_, _, fields| {
        let s = fields.join("\n");
        let r = describe(&s)?;
        Ok((s, r))
    },
    fields_of: |d| lab_form::joined::<3>(d, '\n'),
};
