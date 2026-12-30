use super::{model::Setup, view};
use lince_scene::Value;
use nucleus::canvas::declaration::{Definition, fields};
use std::{fmt::Write, fs};
use tempfile::TempDir;

const PRESET: &str =
    include_str!("../../../../../../institute/workspaces/Ailuros.sandbox/Workspace.lingua");

fn workspace(s: Setup, issue: bool) -> Result<String, String> {
    let mut def = Definition::parse(PRESET)?;
    def.uid = nucleus::new_uid("r");
    def.name = if issue {
        "Ailuros repair kit"
    } else {
        "Ailuros diagnosis"
    }
    .into();
    def.description="Open Board and run acceptance. Check the sensor trace, repair faults and repeat the rover stopping test.".into();
    let bench = def
        .layout
        .items
        .iter_mut()
        .find(|i| i.kind == "ailuros-workbench")
        .ok_or("Missing bench in template")?;
    for (key, value) in s.settings() {
        let v = match value {
            Value::Bool(v) => v.into(),
            Value::Int(v) => v.into(),
            _ => return Err(format!("Unsupported bench setting {key}")),
        };
        bench.config.insert(fields::field(&key).to_owned(), v);
    }
    def.render()
}

fn prepare(s: Setup, issue: bool) -> Result<TempDir, String> {
    let kit = if issue { Some(s.qualify()?) } else { None };
    let board = s.board()?;
    let doc = &board.doc;
    let folder = tempfile::Builder::new()
        .prefix(if issue {
            "Ailuros-repair-"
        } else {
            "Ailuros-diagnosis-"
        })
        .suffix(".sandbox")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let write = |name: &str, bytes: &[u8]| {
        fs::write(folder.path().join(name), bytes).map_err(|e| e.to_string())
    };
    write("Workspace.lingua", workspace(s, issue)?.as_bytes())?;
    write("board.json", &doc.save()?)?;
    let [width, height] = view::SIZE;
    image::save_buffer_with_format(
        folder.path().join("board.png"),
        &view::board(s, doc),
        width,
        height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|e| e.to_string())?;
    let cover = super::cover::Cover::fit(s, doc)?;
    image::save_buffer_with_format(
        folder.path().join("cover.png"),
        &view::cover(&cover),
        width,
        height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|e| e.to_string())?;
    write("cover.txt", cover.sheet.as_bytes())?;
    let mut pins = String::from("pad,required,fitted\n");
    let design = doc.design();
    let chip = &design.parts[&design.instances[&3].part];
    for ((_, t), installed) in chip.terminals.iter().zip(s.pinout()) {
        writeln!(pins, "{},{},{}", t.pad, t.label, installed).unwrap();
    }
    write("U1.csv", pins.as_bytes())?;
    let mut trace = String::from("time_ms,gate_V,lamp_mA,lamp_mW\n");
    for r in (Setup { target: true, ..s }).capture(&board)? {
        writeln!(
            trace,
            "{},{:.6},{:.6},{:.6}",
            r.ns / 1_000_000,
            r.gate_v,
            r.amps * 1000.,
            r.watts * 1000.
        )
        .unwrap();
    }
    write("target-pass.csv", trace.as_bytes())?;
    if let Some(kit) = kit {
        for (name, text) in kit.files {
            write(&name, text.as_bytes())?;
        }
        write("cover-length.svg", cover.drawing()?.as_bytes())?;
        write("movement.json", &kit.bytes)?;
        write("acceptance.txt", kit.report.as_bytes())?;
    }
    Ok(folder)
}

pub(super) fn export(s: Setup, issue: bool) -> Result<String, String> {
    let path = prepare(s, issue)?.keep();
    Ok(format!("Exported · {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nucleus::canvas::{Component, Mutation};

    fn second_builder(folder: TempDir) -> Setup {
        let raw = fs::read_to_string(folder.path().join("Workspace.lingua")).unwrap();
        let def = Definition::parse(&raw).unwrap();
        let plan = def.copy(&nucleus::new_uid("request")).unwrap();
        drop(folder);
        for op in plan.operations() {
            if let Mutation::AddWithMetadata {
                component: Component::Native { kind, settings, .. },
                ..
            } = op
                && kind == "ailuros-workbench"
            {
                let pairs = settings
                    .iter()
                    .map(|(key, value)| {
                        let setting = if let Some(b) = value.as_bool() {
                            Value::Bool(b)
                        } else {
                            Value::Int(value.as_i64().unwrap())
                        };
                        (key.as_str().into(), setting)
                    })
                    .collect::<Vec<_>>();
                return Setup::read(&pairs);
            }
        }
        panic!("Missing workbench")
    }

    #[test]
    fn another_builder_can_repair_the_fault_without_the_source() {
        let sent = Setup {
            target: true,
            jumper: true,
            reversed: true,
            load: 200,
            delay: 120,
            steering: -10,
            ..Setup::default()
        };
        assert!(prepare(sent, true).is_err());
        let folder = prepare(sent, false).unwrap();
        assert!(!folder.path().join("top.gbr").exists());
        assert!(!folder.path().join("acceptance.txt").exists());
        let mut copy = second_builder(folder);
        assert_eq!(copy, sent);
        assert!(copy.qualify().err().unwrap().contains("pad 11"));
        copy.reversed = false;
        let kit = prepare(copy, true).unwrap();
        for file in [
            "top.gbr",
            "bottom.gbr",
            "U1.csv",
            "acceptance.txt",
            "bom.csv",
            "board.png",
            "cover.png",
            "cover-length.svg",
            "movement.json",
        ] {
            assert!(kit.path().join(file).metadata().unwrap().len() > 0);
        }
        let trace = fs::read_to_string(kit.path().join("target-pass.csv")).unwrap();
        assert_eq!(trace.lines().count(), 181);
        assert_eq!(second_builder(kit), copy);
    }
}
