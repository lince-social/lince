//! Read and write a bounded IFC4 part. The scene retains the authority to
//! accept geometry and allocate placement identities.
use super::{METHOD, Pid, Sketch, Solid, TOL_MM};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use lince_document::building::bracket::{Bracket, MAX_FILE};
use std::{
    cell::{Cell, RefCell},
    fs::File,
    io::{Read, Write},
    path::Path,
    rc::Rc,
    sync::Arc,
};

fn capture(
    pid: Pid,
    s: &Solid,
    [designation, revision, material]: [String; 3],
) -> Result<Bracket, String> {
    s.sketch.validate()?;
    if s.xyz.len() > 1024 || s.triangles.len() > 2048 {
        return Err("The accepted solid exceeds the IFC bracket limits.".into());
    }
    let k = s.sketch;
    Ok(Bracket {
        id: pid.0,
        designation,
        revision,
        material,
        mm: [k.width, k.depth, k.height, k.bore, k.fillet, k.shell],
        top_scale: k.top_scale,
        net_m3: s.exact_mm3 / 1e9,
        xyz_mm: s.xyz.clone(),
        triangles: s.triangles.clone(),
    })
}

fn sketch(part: &Bracket) -> Sketch {
    let [width, depth, height, bore, fillet, shell] = part.mm;
    Sketch {
        width,
        depth,
        height,
        bore,
        fillet,
        shell,
        top_scale: part.top_scale,
    }
}

fn matches(part: &Bracket, solid: &Solid) -> bool {
    sketch(part) == solid.sketch
        && (solid.exact_mm3 - part.net_m3 * 1e9).abs() <= 1e-10 * solid.exact_mm3.abs().max(1.)
        && part.triangles == solid.triangles
        && part.xyz_mm.len() == solid.xyz.len()
        && part
            .xyz_mm
            .iter()
            .flatten()
            .zip(solid.xyz.iter().flatten())
            .all(|(a, b)| (a - b).abs() <= TOL_MM)
}

fn exchange(path: &Path, export: Option<Bracket>) -> Result<Bracket, String> {
    exchange_with(path, export, |input| {
        super::super::panel::material_file::run_method(METHOD, input)
    })
}

fn exchange_with(
    path: &Path,
    export: Option<Bracket>,
    rebuild: impl FnOnce(Vec<u8>) -> Result<Vec<u8>, String>,
) -> Result<Bracket, String> {
    let text = if let Some(part) = &export {
        part.write(&chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))?
    } else {
        if !path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE as u64)
        {
            return Err("Choose an existing IFC file up to 1 MiB.".into());
        }
        let mut text = String::new();
        File::open(path)
            .and_then(|f| f.take(MAX_FILE as u64 + 1).read_to_string(&mut text))
            .map_err(|e| e.to_string())?;
        text
    };
    let part = Bracket::read(&text)?;
    if export.as_ref().is_some_and(|expected| *expected != part) {
        return Err("Reopening changed the exported bracket.".into());
    }
    let k = sketch(&part);
    k.validate()?;
    let input = serde_json::to_vec(&k).map_err(|e| e.to_string())?;
    let output = rebuild(input)?;
    let rebuilt: Solid = serde_json::from_slice(&output).map_err(|e| e.to_string())?;
    if !matches(&part, &rebuilt) {
        return Err("IFC dimensions, volume and mesh disagree with the native model.".into());
    }
    if export.is_some() {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        file.write_all(text.as_bytes())
            .and_then(|_| file.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        file.persist_noclobber(path).map_err(|e| e.to_string())?;
    }
    Ok(part)
}

pub(super) fn controls(
    w: &mut World,
    body: NodeIdx,
    pid: Pid,
    accepted: &Rc<RefCell<Option<Solid>>>,
) {
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::MUTED,
        "IFC4 · one tessellated bracket, local millimetres, net volume in m³. Reopen reads the exported subset and compares it with this placement. The accepted solid stays unchanged.",
    );
    let row = look::row(w, body, 6.);
    let inputs = [
        ("Designation", "Bracket"),
        ("Design revision", "1"),
        ("Material", ""),
    ]
    .map(|(caption, initial)| {
        let column = look::column(w, row, 2.);
        look::field(w, column, caption, initial, 128)
    });
    let path = look::field(w, body, "IFC file", "", 4096);
    let row = look::wrap_row(w, body);
    let status = w.signal(Arc::<str>::from(""));
    let busy = Rc::new(Cell::new(false));
    for (label, write) in [("Export accepted IFC", true), ("Reopen IFC bracket", false)] {
        let accepted = accepted.clone();
        let busy = busy.clone();
        look::button(w, row, label, move |w| {
            if busy.get() {
                return;
            }
            let filename = look::field_text(w, path);
            if filename.is_empty() {
                w.set(
                    status,
                    "Enter a file path. Export requires a new file.".into(),
                );
                return;
            }
            let destination = crate::place_form::path(&filename);
            let fields = inputs.map(|n| look::field_text(w, n));
            let export = if write {
                let accepted = accepted.borrow();
                let Some(solid) = accepted.as_ref() else {
                    w.set(status, "Accept a solid before exporting.".into());
                    return;
                };
                match capture(pid, solid, fields.clone()) {
                    Ok(part) => Some(part),
                    Err(e) => {
                        w.set(status, e.into());
                        return;
                    }
                }
            } else {
                None
            };
            w.set(
                status,
                "Checking IFC geometry against the native bracket…".into(),
            );
            busy.set(true);
            let busy = busy.clone();
            let accepted = accepted.clone();
            crate::study_waiter::wait(
                w,
                move || exchange(&destination, export),
                move |w, result| {
                    busy.set(false);
                    if w.peek(status).is_none() {
                        return;
                    }
                    let part = match result {
                        Ok(part) => part,
                        Err(e) => {
                            w.set(status, e.into());
                            return;
                        }
                    };
                    if !write
                        && look::field_text(w, path) == filename
                        && inputs.map(|n| look::field_text(w, n)) == fields
                    {
                        for (n, value) in inputs.into_iter().zip([
                            &part.designation,
                            &part.revision,
                            &part.material,
                        ]) {
                            w.set_field_text(n, value);
                        }
                    }
                    let geometry = match accepted.borrow().as_ref() {
                        None => "no accepted solid",
                        Some(solid) if matches(&part, solid) => "matches accepted geometry",
                        Some(_) => "differs from accepted geometry",
                    };
                    let identity = if part.id == pid.0 {
                        "same placement"
                    } else {
                        "different placement"
                    };
                    w.set(status, format!(
                    "{} · {} rev {} · {} · {} · {} · {}\nDimensions {:?} mm · top scale {} · {} triangles · {:.5} mm³ · {geometry}",
                    if write { "Exported and checked" } else { "Reopened and checked" },
                    part.designation, part.revision, part.material, part.global_id(), Pid(part.id),
                    identity, part.mm, part.top_scale, part.triangles.len(), part.net_m3 * 1e9
                ).into());
                },
            );
        });
    }
    look::status(w, body, "IFC bracket exchange", move |w| w.get(status));
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_laboratory::bracket::{history::BRACKET, method};

    fn native(input: Vec<u8>) -> Result<Vec<u8>, String> {
        method(&input, &[])
    }

    #[test]
    fn new_file_preserves_placement_properties_and_closed_native_geometry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("steel.ifc");
        let pid = Pid(0x00112233445566778899aabbccddeeff);
        let solid = Solid::build(BRACKET).unwrap();
        let part = capture(
            pid,
            &solid,
            ["Rod's bracket".into(), "A.2".into(), "Steel".into()],
        )
        .unwrap();
        let written = exchange_with(&path, Some(part), native).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        for needle in [
            "FILE_SCHEMA(('IFC4'))",
            "IFCDISCRETEACCESSORY('004I8pH5LcTuYPghlCtUx$',$,'Rod''s bracket'",
            "'00112233445566778899aabbccddeeff',.BRACKET.",
            "IFCTRIANGULATEDFACESET(#12,$,.T.,",
            "IFCMATERIAL('Steel',$,$)",
            "IFCIDENTIFIER('A.2')",
            "IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)",
            "IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.)",
            "IFCQUANTITYLENGTH('Width',$,#4,80.,$)",
            "IFCQUANTITYVOLUME('NetVolume',$,#5,",
        ] {
            assert!(text.contains(needle), "{needle}");
        }
        let part = exchange_with(&path, None, native).unwrap();
        assert!(part == written);
        assert_eq!(part.id, pid.0);
        assert_eq!(part.mm, [80., 40., 8., 10., 0., 0.]);
        let exact = (3200. - 25. * std::f64::consts::PI) * 8. / 1e9;
        assert!((part.net_m3 - exact).abs() < 1e-17);
        assert!(matches(&part, &solid));
        let mut other = written;
        other.id += 1;
        assert_ne!(part.global_id(), other.global_id());
        assert!(exchange_with(&path, Some(other), native).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        for (from, to) in [
            ("004I8pH5LcTuYPghlCtUx$", "004I8pH5LcTuYPghlCtUx0"),
            (".MILLI.", "$"),
            ("#12,$,.T.", "#12,$,.F."),
            ("(#16),#18", "(#9),#18"),
        ] {
            assert!(
                Bracket::read(&text.replacen(from, to, 1)).is_err(),
                "{from}"
            );
        }
    }

    #[test]
    fn disagreement_with_native_rebuild_never_publishes_or_mutates_the_solid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mismatch.ifc");
        let accepted = Solid::build(BRACKET).unwrap();
        let previous = serde_json::to_vec(&accepted).unwrap();
        for field in ["mesh", "volume", "width"] {
            let mut part = capture(
                Pid(1),
                &accepted,
                ["Bracket".into(), "1".into(), "Steel".into()],
            )
            .unwrap();
            match field {
                "mesh" => part.xyz_mm[0][0] += 2. * TOL_MM,
                "volume" => part.net_m3 *= 1.01,
                _ => part.mm[0] = 100.,
            }
            let text = part.write("2026-01-01T00:00:00Z").unwrap();
            let reason = exchange_with(&path, Some(part), native).err().unwrap();
            assert!(reason.contains("disagree"), "{field}: {reason}");
            assert!(!path.exists());
            std::fs::write(&path, text).unwrap();
            let reason = exchange_with(&path, None, native).err().unwrap();
            assert!(reason.contains("disagree"), "{field}: {reason}");
            std::fs::remove_file(&path).unwrap();
            assert_eq!(serde_json::to_vec(&accepted).unwrap(), previous);
        }
    }
}
