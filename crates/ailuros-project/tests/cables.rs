//! 10, "Author a cable": cavities, splices, shields and returns; the continuity checklist;
//! observations kept per physical cable through a design change; the harness 05 routes.

use lince_ailuros_project::cables::{
    Authored, Cables, Observation, checklist_text, harnesses, parse_cavities,
};
use lince_ecad::prototype::Cable;

fn cable(cavities: &str, shield: bool) -> Authored {
    Authored {
        ends: ["head".to_owned(), "base".to_owned()],
        cable: Cable {
            face: "J5".to_owned(),
            cavities: parse_cavities(cavities).expect("the cavities read"),
            length_nm: 250_000_000,
            shield,
        },
    }
}

#[test]
fn a_cable_is_authored_checked_measured_per_unit_and_handed_to_routing() {
    let mut cables = Cables::new();
    cables
        .author("C1", cable("1:J5.1>P5.1; 2:J5.2>P5.2 return 1; 3:J5.3>P5.3 via S1", true))
        .unwrap();
    let text = checklist_text(&cables, "C1").unwrap();
    assert!(text.contains("3 cavities, 0.25 m, shielded"), "{text}");
    assert!(text.contains("J5.3 → S1: unmeasured") && text.contains("S1 → P5.3"), "{text}");
    assert!(text.contains("J5 shield → shield return"), "{text}");

    // A return of an absent conductor is refused, and nothing changes.
    let before = cables.clone();
    assert!(cables.author("C2", cable("1:J5.1>P5.1 return 9", false)).is_err());
    assert_eq!(cables, before);
    assert!(parse_cavities("1:J5.1>P5.1; 1:J5.2>P5.2").is_err(), "a cavity written twice");

    // Two physical cables of one design keep their own readings.
    for (serial, ohms) in [("SN-1", Some(0.05)), ("SN-2", None)] {
        cables
            .observe(Observation {
                cable: "C1".to_owned(),
                serial: serial.to_owned(),
                leg: ["J5.1".to_owned(), "P5.1".to_owned()],
                ohms,
            })
            .unwrap();
    }
    let text = checklist_text(&cables, "C1").unwrap();
    assert!(text.contains("J5.1 → P5.1: SN-1 0.05 Ω, SN-2 open"), "{text}");

    // A revised design drops cavity 1: the reading stays with its cable, said as earlier.
    cables.author("C1", cable("2:J5.2>P5.2; 3:J5.3>P5.3 via S1", false)).unwrap();
    let text = checklist_text(&cables, "C1").unwrap();
    assert!(text.contains("kept from an earlier design of this cable"), "{text}");
    assert_eq!(cables.observations.len(), 2);

    // An observation of that removed leg cannot be entered as new.
    let before = cables.clone();
    assert!(cables.observe(cables.observations[0].clone()).is_err());
    assert_eq!(cables, before);
    let mut orphaned = cables.clone();
    orphaned.observations[0].cable = "C9".into();
    assert!(Cables::read(Some(&serde_json::to_vec(&orphaned).unwrap())).is_err());

    // It writes, reads back and hands 05 its ends and length.
    let read = Cables::read(Some(&cables.write().unwrap())).unwrap();
    assert_eq!(read, cables);
    let harness = &harnesses(&read)[0];
    assert_eq!(harness.ends, ["head".to_owned(), "base".to_owned()]);
    assert!((harness.length_m - 0.25).abs() < 1e-12);
    assert_eq!(harness.conductors, 2);
    assert!(cables
        .observe(Observation {
            cable: "C9".to_owned(),
            serial: "SN-3".to_owned(),
            leg: ["a".to_owned(), "b".to_owned()],
            ohms: Some(1.0),
        })
        .is_err());
}
