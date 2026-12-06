use crate::{
    lab_form,
    store::{ComponentKinds, Entry},
};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "workspace.sheet_pattern",
    name: "Sheet-metal pattern",
    description: "Unfold a constant-thickness strip and refold its dimensioned bend lines.",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.sheet_pattern.seeded",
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
use lince_world::sheet_metal::{self, Bend, Stock};
const INITIAL: &str = "channel@1|2 40 0.4|30 50 30|4 90;4 -90|folded";
fn nums(s: &str) -> Result<Vec<f64>, String> {
    s.split_whitespace()
        .map(|x| x.parse().map_err(|_| format!("invalid number {x}")))
        .collect()
}
fn describe(s: &str) -> Result<String, String> {
    let p: Vec<_> = s.split('|').collect();
    let &[name, stock, straight, bends, mode] = p.as_slice() else {
        return Err("invalid sheet recipe".into());
    };
    if name.is_empty() {
        return Err("source region required".into());
    }
    let values = nums(stock)?;
    let &[thickness, width, k] = values.as_slice() else {
        return Err("expected thickness, width, K factor".into());
    };
    let bends = bends
        .split(';')
        .filter(|x| !x.trim().is_empty())
        .map(|x| {
            let v = nums(x)?;
            let &[inside_radius, angle_deg] = v.as_slice() else {
                return Err("expected radius and angle".into());
            };
            Ok(Bend {
                inside_radius,
                angle_deg,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let flat = sheet_metal::unfold(
        Stock {
            thickness,
            width,
            k,
        },
        &nums(straight)?,
        &bends,
    )?;
    let mut text = format!(
        "Source {name} · stock → tangent flanges → cylindrical bends → {mode}\nThickness {thickness} mm · K {k} · blank {:.5} × {width} mm",
        flat.length
    );
    for (i, b) in flat.bends.iter().enumerate() {
        text.push_str(&format!(
            "\nBend {} · flat line {:.5} mm · R{} mm · {}° · source {:?}",
            i + 1,
            b.station,
            b.bend.inside_radius,
            b.bend.angle_deg,
            flat.trace_to_flat(2 * i as u64 + 2)
        ));
    }
    if mode == "folded" {
        let folded = flat.refold()?;
        text.push_str(&format!(
            "\nRefolded flange tangent lengths {:?} mm\nEnd {:?} mm in local XZ · net turn {}°",
            folded.tangent_lengths,
            folded.rows.last().map(|r| r.1),
            folded.turning_degrees
        ));
    }
    Ok(text)
}
/// The accepted strip without its flat or folded state.
fn fields_of(doc: &str) -> Vec<Option<String>> {
    doc.rsplit_once('|')
        .map_or_else(Vec::new, |(fields, _)| lab_form::joined::<4>(fields, '|'))
}
const FORM: lab_form::Form = lab_form::Form {
    initial: INITIAL,
    fields: &[
        ("Revision", "channel@1"),
        ("Thickness, blank width (mm), K factor", "2 40 0.4"),
        ("Straight flange tangent lengths (mm)", "30 50 30"),
        (
            "Inside radius (mm) and signed angle (deg) per bend",
            "4 90;4 -90",
        ),
    ],
    actions: &["Accept and unfold", "Refold accepted pattern"],
    describe,
    edit: |old, a, v| {
        let doc = if a == "Refold accepted pattern" {
            let (prefix, _) = old.rsplit_once('|').ok_or("invalid accepted strip")?;
            format!("{prefix}|folded")
        } else {
            format!("{}|flat", v.join("|"))
        };
        let shown = describe(&doc)?;
        Ok((doc, shown))
    },
    fields_of,
};
