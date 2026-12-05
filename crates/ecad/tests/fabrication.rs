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
