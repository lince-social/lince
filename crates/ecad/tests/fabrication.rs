use lince_ecad::{Document, Pin, fabrication::*};
#[test]
fn pcb_export_roundtrip() {
    let d = Document::reopen(include_bytes!("fixtures/b43.json")).unwrap();
    let f = export(&d, 1).unwrap();
    let nets = read_netlist(&f["netlist.d356"]).unwrap();
    for (&id, i) in &d.design().instances {
        for (&t, term) in &d.design().parts[&i.part].terminals {
            let n = d
                .design()
                .select(Pin {
                    instance: id,
                    terminal: t,
                })
                .unwrap()
                .net;
            assert_eq!(
                nets[&(i.label.clone(), term.pin.clone())],
                n.map(|j| d.design().nets[&j].name.as_str())
                    .unwrap_or("N/C")
            );
        }
    }
    assert!(f["plated.xnc"].contains("X2.000000Y2.000000"));
    assert!(f["top.gbr"].contains("%TO.N,VCC*%"));
    assert!(export(&d, 0).is_err());
}

#[test]
fn b43_copper_drills_and_assembly_are_independent_of_net_labels() {
    use lince_ecad::fabrication_review::compare;
    let doc = Document::reopen(include_bytes!("fixtures/b43.json")).unwrap();
    let files = export(&doc, doc.revision()).unwrap();
    let review = compare(&doc, &files).unwrap();
    assert_eq!(
        (review.holes, review.packages, review.terminals, review.nets),
        (13, 6, 12, 5)
    );

    // Cut either copper layer without changing TO.N or IPC. Then separately
    // corrupt provenance, via plating, tool size and assembly instructions.
    for (name, from, to, reason) in [
        (
            "top.gbr",
            "X10000000Y2000000D01",
            "X9000000Y2000000D01",
            "open copper",
        ),
        (
            "bottom.gbr",
            "X25000000Y10000000D01",
            "X24000000Y10000000D01",
            "open copper",
        ),
        ("bottom.gbr", "TO.P,J1,1", "TO.P,J1,2", "incorrect TO.P"),
        ("top.gbr", "TO.N,VCC", "TO.N,GND", "TO.N differs"),
        ("plated.xnc", "X17.000000", "X17.001000", "plated hole"),
        ("plated.xnc", "T2C0.400000", "T2C0.401000", "plated hole"),
        ("bom.csv", "Output_PTH", "Power_PTH", "BOM group"),
        (
            "placement.csv",
            "25.000000",
            "25.001000",
            "placement differs",
        ),
        ("placement.csv", ",0,Top", ",90,Top", "placement differs"),
    ] {
        let mut altered = files.clone();
        altered.insert(name.into(), files[name].replacen(from, to, 1));
        let err = compare(&doc, &altered).err().expect(name);
        assert!(err.contains(reason), "{name}: {err}");
    }
}

#[test]
fn unsupported_last_pad_or_inexact_placement_refuses_the_whole_export() {
    let doc = Document::reopen(include_bytes!("fixtures/b43.json")).unwrap();
    for diameter in [400_000, 10_000_000] {
        let mut design = doc.design().clone();
        let part = design.parts.values_mut().next_back().unwrap();
        part.terminals.values_mut().next_back().unwrap().diameter = diameter;
        let bad = Document::new(2, design).unwrap();
        assert!(
            export(&bad, bad.revision())
                .unwrap_err()
                .contains("unsupported IPC pad")
        );
    }
    let mut design = doc.design().clone();
    design.instances.values_mut().next_back().unwrap().board_at[0] += 1;
    let bad = Document::new(3, design).unwrap();
    assert!(
        export(&bad, bad.revision())
            .unwrap_err()
            .contains("exact IPC")
    );
}
