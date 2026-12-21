//! OpenROAD-flow-scripts' non-manufacturable teaching platform. Only the
//! Actions scratch directory holds upstream bytes. The local study supplements
//! these with illustrative transistor models, never a foundry device claim.
use super::*;
use chip::{
    library::{Direction, Layer, Material, Rule, Rules, Stack, template},
    models::Models,
    process::{Asset, Corner, Terms},
    technology::{Conditions, Kit},
};
use lince_ailuros_package::dependencies::Item;
use lince_ailuros_project::{
    dependencies::{Change, Decision, Permissions},
    session::sha256_hex,
};
use std::{collections::BTreeMap, path::PathBuf};

const REV: &str = "bf9f1d2b54e0a34cd87dc9c09b47aa2719a8d15b";
const SOURCE: &str = "https://github.com/The-OpenROAD-Project/OpenROAD-flow-scripts/tree/bf9f1d2b54e0a34cd87dc9c09b47aa2719a8d15b/flow/platforms/nangate45";

fn routing() -> Kit {
    let mut k = template::kit();
    k.dbu_per_um = 2000;
    let r = &mut k.routing;
    r.first = "metal2".into();
    r.last = "metal10".into();
    r.rail = "metal1".into();
    r.horizontal = "metal5".into();
    r.vertical = "metal4".into();
    r.clock_buffer = "CLKBUF_X3".into();
    r.core_space_um = 3.;
    r.rail_width_um = 0.17;
    r.strap_width_um = 0.48;
    r.strap_offset_um = 2.;
    r.strap_pitch_um = 10.;
    k
}

fn cells() -> (Library, Models) {
    let mut cells = template::cells();
    let mut models = template::models();
    cells.site = "FreePDK45_38x28_10R_NP_162NW_34O".into();
    for (original, name, width, aliases) in [
        (
            "AND2",
            "AND2_X1",
            760,
            &[("A", "A1"), ("B", "A2"), ("Y", "ZN")][..],
        ),
        (
            "OR2",
            "OR2_X1",
            760,
            &[("A", "A1"), ("B", "A2"), ("Y", "ZN")],
        ),
        ("XOR2", "XOR2_X1", 1140, &[("Y", "Z")]),
        ("DFF", "DFF_X1", 3230, &[]),
        ("CKBUF", "CLKBUF_X3", 950, &[("Z", "internal"), ("Y", "Z")]),
    ] {
        let mut model = models.circuits.remove(original).unwrap();
        let rename = |port: &mut String| {
            if let Some((_, replacement)) = aliases.iter().find(|(old, _)| *old == port.as_str()) {
                *port = (*replacement).into();
            }
        };
        model.inputs.iter_mut().for_each(rename);
        rename(&mut model.output);
        for t in model.transistors.values_mut() {
            rename(&mut t.gate);
            rename(&mut t.source);
            rename(&mut t.drain);
        }
        model.width_nm = width;
        model.height_nm = 1400;
        if let Some(cell) = cells.cells.values_mut().find(|c| c.name == original) {
            cell.name = name.into();
            cell.inputs = model.inputs.clone().try_into().unwrap();
            cell.output = model.output.clone();
            cell.width_nm = width;
            cell.height_nm = model.height_nm;
        }
        models.circuits.insert(name.into(), model);
    }
    (cells, models)
}

// A SPACINGTABLE also has WIDTH rows. Its first column is a threshold,
// not the nominal width of the conductor.
fn scalar(body: &str, key: &str) -> f64 {
    let mut found = body.lines().filter_map(|line| {
        let field = line.trim().strip_prefix(key)?.strip_suffix(';')?.trim();
        field.parse::<f64>().ok()
    });
    let value = found.next().unwrap_or_else(|| panic!("missing LEF scalar {key}"));
    assert!(found.next().is_none(), "ambiguous LEF scalar {key}");
    value
}

#[test]
fn routing_width_is_independent_of_spacing_table_thresholds() {
    let layer = "SPACINGTABLE\n  WIDTH 0.0000 0.8000 0.8000\n  WIDTH 0.9000 0.8000 0.9000 ;\n  WIDTH 0.8 ;";
    assert_eq!(scalar(layer, "WIDTH "), 0.8);
}

// Match the published LEF defaults. The study uses nominal widths and a
// conservative grid for display. OpenROAD receives the complete LEF and
// RCX model, including the spacing tables, unchanged.
fn layers(tech: &[u8]) -> (Stack, Rules) {
    let mut layers = BTreeMap::new();
    let mut vias = BTreeMap::new();
    let mut rules = Rules {
        grid_nm: 5,
        layers: BTreeMap::new(),
    };
    let lef = std::str::from_utf8(tech).unwrap();
    let mut add = |name: String, number, width, spacing, enclosure, material| {
        layers.insert(
            name.clone(),
            Layer {
                nominal_nm: width,
                number,
                datatype: 0,
                material,
            },
        );
        rules.layers.insert(
            name,
            Rule {
                width_nm: width,
                spacing_nm: spacing,
                enclosure_nm: enclosure,
            },
        );
    };
    for n in 1..=10 {
        let metal = format!("metal{n}");
        let body = |name: &str| {
            let start = format!("\nLAYER {name}\n");
            let end = format!("\nEND {name}");
            lef.split_once(&start)
                .unwrap()
                .1
                .split_once(&end)
                .unwrap()
                .0
        };
        let value = |name: &str, key: &str| -> f64 {
            scalar(body(name), key)
        };
        let width = (1000. * value(&metal, "WIDTH ")).round() as u32;
        let direction = if n % 2 == 0 {
            Direction::Vertical
        } else {
            Direction::Horizontal
        };
        let conductor = Material::Conductor {
            direction,
            sheet_ohm: value(&metal, "RESISTANCE RPERSQ "),
            area_ff_um2: value(&metal, "CAPACITANCE CPERSQDIST ") * 1000.,
            edge_ff_um: value(&metal, "EDGECAPACITANCE ") * 1000.,
        };
        add(
            metal.clone(),
            2 * n - 1,
            width,
            if n == 1 { 65 } else { width },
            0,
            conductor,
        );
        if n == 10 {
            break;
        }
        let cut = format!("via{n}");
        let gap = (1000. * value(&cut, "SPACING ")).round() as u32;
        let material = Material::Cut {
            joins: [metal, format!("metal{}", n + 1)],
            ohm: value(&cut, "RESISTANCE "),
        };
        let size = (1000. * value(&cut, "WIDTH ")).round() as u32;
        add(cut.clone(), n * 2, size, gap, 5, material);
        for id in lef.lines().filter_map(|line| line.strip_prefix("VIA ")) {
            let id = id.split_whitespace().next().unwrap();
            if id.starts_with(&format!("{cut}_")) {
                vias.insert(id.to_string(), cut.clone());
            }
        }
    }
    (Stack { layers, vias }, rules)
}

fn bind(s: &mut Session, key: &str, view: View, data: Vec<u8>) -> Asset {
    let member = format!("logic/process/study/{key}{}", view.extension());
    let sha256 = sha256_hex(&data);
    let dep = format!("study-{key}");
    let upstream = matches!(
        view,
        View::Technology | View::Cells | View::Liberty | View::Extraction
    );
    let (license, source, revision) = if upstream {
        ("Apache-2.0", SOURCE, REV)
    } else {
        ("LicenseRef-StudyOnly", "local test fixture", "1")
    };
    s.stage_source(&member, data, Role::Source).unwrap();
    let item = Item {
        affects: vec![format!("silicon.study.{key}")],
        alternative: None,
        digest_scope: None,
        id: dep.clone(),
        included: true,
        kind: "process-view".into(),
        license: license.into(),
        origin: source.into(),
        reason: None,
        redistribution: "local".into(),
        revision: revision.into(),
        sha256: Some(sha256.clone()),
        source: source.into(),
    };
    change(s, Edit::Dependency(Change::Add(Box::new(item))));
    let choice = Decision::accept(&dep, "reference study");
    let rights = Permissions {
        project: true,
        manufacture: false,
        bundle: false,
    };
    change(
        s,
        Edit::Dependency(Change::Authorize(Box::new(choice), rights)),
    );
    println!("{member} {sha256}");
    Asset {
        view,
        member,
        sha256,
        revision: revision.into(),
        dependency: dep,
        license: license.into(),
        terms: Terms::Local,
    }
}

pub(super) fn local(s: &mut Session) -> Selection {
    let folder = PathBuf::from(std::env::var_os("LINCE_SILICON_KIT").unwrap());
    let get = |path: &str| std::fs::read(folder.join(path)).unwrap();
    let tech = get("technology.lef");
    let (stack, rules) = layers(&tech);
    for (number, width) in [70, 70, 70, 140, 140, 140, 400, 400, 800, 800].into_iter().enumerate() {
        let layer = format!("metal{}", number + 1);
        assert_eq!(stack.layers[&layer].nominal_nm, width, "{layer}");
    }
    stack.validate(&routing(), &rules).unwrap();
    let (lib, models) = cells();
    let corner = Corner {
        liberty: "lib".into(),
        conditions: "typical".into(),
        voltage: 1.1,
        temperature_c: 25.,
    };
    let conditions = Conditions {
        corner: "tt".into(),
        voltage: corner.voltage,
        temperature_c: corner.temperature_c,
        process_factor: 1.,
        extraction: "rcx".into(),
    };
    let mut assets = BTreeMap::new();
    for (key, view, data) in [
        ("tech", View::Technology, tech),
        ("cells", View::Cells, get("cells.lef")),
        ("lib", View::Liberty, get("typical.lib")),
        ("rcx", View::Extraction, get("rcx.rules")),
        ("kit", View::Kit, serde_json::to_vec(&routing()).unwrap()),
        ("logic", View::Logic, serde_json::to_vec(&lib).unwrap()),
        (
            "layers",
            View::LayerMap,
            serde_json::to_vec(&stack).unwrap(),
        ),
        (
            "devices",
            View::Devices,
            serde_json::to_vec(&models).unwrap(),
        ),
        ("rules", View::Rules, serde_json::to_vec(&rules).unwrap()),
        (
            "typical",
            View::Corner,
            serde_json::to_vec(&conditions).unwrap(),
        ),
    ] {
        assets.insert(key.into(), bind(s, key, view, data));
    }
    let process = Process {
        id: "study".into(),
        revision: REV.into(),
        assets,
        corners: BTreeMap::from([("tt".into(), corner)]),
    };
    let choice = Selection {
        process: process.id.clone(),
        corners: vec!["tt".into()],
        constraints: "logic/pipeline.sdc".into(),
        views: process.assets.keys().cloned().collect(),
        utilization_percent: 30,
        aspect: 1.,
    };
    let manifest = serde_json::to_vec(&process).unwrap();
    s.stage_source(&Process::path(&process.id), manifest, Role::Source)
        .unwrap();
    s.stage_source(
        &choice.constraints,
        Clock::default().sdc().unwrap().into_bytes(),
        Role::Source,
    )
    .unwrap();
    process.freeze(s, &choice, false).unwrap();
    let refusal = process.freeze(s, &choice, true).unwrap_err();
    assert!(refusal.contains("Withhold"), "{refusal}");
    assert!(process.independent(s, &choice).is_err());
    choice
}
