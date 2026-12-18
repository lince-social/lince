use lince_ecad::{Document, Pin, Side, fabrication::*};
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
    // The drill file states y up, as KiCad's does: the hole at (2, 2) mm is drilled at Y-2.
    assert!(f["plated.xnc"].contains("X2.000000Y-2.000000"));
    assert!(f["top.gbr"].contains("%TO.N,VCC*%"));
    assert!(export(&d, 0).is_err());
}

/// `b43` places nothing mirrored, and every one of its terminals is a plated hole through the
/// board, whose copper reaches the whole stack from either face. Nothing a mirror can change
/// reaches this card, so its delivery is byte for byte the one published before a mirrored
/// placement was accounted for anywhere. Both ends of that are asserted: the design, where every
/// land's delivered face equals the face it states, and the artworks, where every land is flashed
/// on those faces and on no other.
#[test]
fn b43_carries_no_mirrored_placement_so_its_delivery_is_unchanged() {
    let doc = Document::reopen(include_bytes!("fixtures/b43.json")).unwrap();
    let d = doc.design();
    assert!(
        d.instances.values().all(|i| !i.mirrored),
        "no occurrence of b43 is mirrored"
    );
    assert_eq!(d.nets.len(), 5, "and it still gives its five nets");
    for (&instance, i) in &d.instances {
        for (&terminal, t) in &d.parts[&i.part].terminals {
            assert!(
                t.hole().through(),
                "{} pin {} is a hole through the board",
                i.label,
                t.pin
            );
            assert_eq!(
                d.pad_side(Pin { instance, terminal }),
                Some(t.layers().side()),
                "and the mirror is the identity on it"
            );
        }
    }
    let files = export(&doc, doc.revision()).unwrap();
    // The flash is found by label and pin, so neither key is needed here.
    for i in d.instances.values() {
        for t in d.parts[&i.part].terminals.values() {
            let flash = format!("%TO.P,{},{}*%", i.label, t.pin);
            let side = t.layers().side();
            let both = t.hole().through() || side == Side::Both;
            assert_eq!(
                files["top.gbr"].contains(&flash),
                both || side == Side::Top,
                "{flash} on the front"
            );
            assert_eq!(
                files["bottom.gbr"].contains(&flash),
                both || side == Side::Bottom,
                "{flash} on the back"
            );
        }
    }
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
            "X10000000Y-2000000D01",
            "X9000000Y-2000000D01",
            "open copper",
        ),
        (
            "bottom.gbr",
            "X25000000Y-10000000D01",
            "X24000000Y-10000000D01",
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
