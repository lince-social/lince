//! Illustrative library inputs for the shared clock selection in the installed
//! editor. Supply no gate map, drawing, saved finding or licensed fabrication
//! process. The reference tool jobs provide their own separate platform.
use super::{Edit, Session, apply};
use lince_ailuros_package::dependencies::Item;
use lince_ailuros_project::{
    dependencies::{Change, Decision, Permissions},
    session::sha256_hex,
    silicon::{
        clock::Clock,
        library::template,
        process::{Process, Terms, View},
    },
};

fn cells() -> String {
    let mut lef = String::new();
    for (name, cell) in template::models().circuits {
        lef.push_str(&format!(
            "MACRO {name}\n SITE row1 ; SIZE {} BY {} ;\n",
            f64::from(cell.width_nm) / 1000.,
            f64::from(cell.height_nm) / 1000.
        ));
        for pin in cell
            .inputs
            .into_iter()
            .chain([cell.output, "VDD".into(), "VSS".into()])
        {
            lef.push_str(&format!("PIN {pin}\nEND {pin}\n"))
        }
        lef.push_str(&format!("END {name}\n"))
    }
    lef
}

const TECH: &str = "UNITS
 DATABASE MICRONS 1000 ;
END UNITS
SITE row1
 CLASS CORE ;
 SIZE 0.2 BY 1.2 ;
END row1
LAYER M1 DIRECTION HORIZONTAL ; WIDTH 0.04 ; END M1
LAYER M2 DIRECTION VERTICAL ; WIDTH 0.04 ; END M2
LAYER M3 DIRECTION HORIZONTAL ; WIDTH 0.04 ; END M3
LAYER M4 DIRECTION VERTICAL ; WIDTH 0.04 ; END M4
LAYER V12 TYPE CUT ; END V12
LAYER V23 TYPE CUT ; END V23
LAYER V34 TYPE CUT ; END V34
";

const LIB: &str = "library(sample) {
time_unit : \"1ns\";
capacitive_load_unit (1, pf);
nom_voltage : 1;
nom_temperature : 25;
nom_process : 1;
}
";

pub(super) fn install(s: &mut Session) -> Result<(), String> {
    let mut kit = Process {
        id: "lab".into(),
        revision: "1".into(),
        assets: Default::default(),
        corners: Default::default(),
    };
    for (key, role) in [
        ("kit", View::Kit),
        ("tech", View::Technology),
        ("cells", View::Cells),
        ("logic", View::Logic),
        ("rules", View::Rules),
        ("devices", View::Devices),
        ("rcx", View::Extraction),
        ("layers", View::LayerMap),
        ("lib", View::Liberty),
        ("point", View::Corner),
    ] {
        let bytes = match role {
            View::Cells => cells(),
            View::Technology => TECH.into(),
            View::Liberty => LIB.into(),
            View::Extraction => "contact exercise only".into(),
            _ => template::starter(role)?,
        }
        .into_bytes();
        let id = format!("lab-{key}");
        let item = Item {
            affects: vec![format!("silicon.lab.{key}")],
            alternative: None,
            digest_scope: None,
            id: id.clone(),
            included: true,
            kind: "process-view".into(),
            license: "CC0-1.0".into(),
            origin: "synthetic".into(),
            reason: None,
            redistribution: "permitted".into(),
            revision: kit.revision.clone(),
            sha256: Some(sha256_hex(&bytes)),
            source: "local contact exercise".into(),
        };
        apply(
            s,
            Edit::Source {
                path: role.path(&kit.id, key)?,
                bytes,
            },
        )?;
        apply(s, Edit::Dependency(Change::Add(Box::new(item))))?;
        apply(
            s,
            Edit::Dependency(Change::Authorize(
                Box::new(Decision::accept(&id, "fixture reviewer")),
                Permissions {
                    project: true,
                    manufacture: false,
                    bundle: false,
                },
            )),
        )?;
        kit.bind(s, key, role, &id, Terms::Local)?;
    }
    kit.add_corner(s, "lib", "point")?;
    kit.save(s)?;
    apply(
        s,
        Edit::Source {
            path: "logic/adder.sdc".into(),
            bytes: Clock::default().sdc()?.into_bytes(),
        },
    )
}
