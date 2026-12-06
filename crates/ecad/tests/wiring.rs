use lince_ecad::{Pin, prototype::*, wiring::*};
#[test]
fn named_open_and_unexpected_pad_locate_the_contact() {
    let d = demo_document().unwrap();
    let mut p = Prototype::new(116, &d);
    for (id, h) in [(1, "bb.E1"), (2, "socket.1")] {
        p.accept(
            &d,
            p.revision(),
            &Command::Seat {
                instance: id,
                pose: Seat {
                    anchor_terminal: 11,
                    anchor_hole: h.into(),
                    quarter_turns: 0,
                },
            },
        )
        .unwrap();
    }
    let before = Comparison::inspect(&d, &p, true).unwrap();
    let pin = Pin {
        instance: 2,
        terminal: 11,
    };
    assert_eq!(before.findings[0].kind, Fault::Open);
    assert_eq!(
        before.probe(pin, &d, &p).unwrap().contact.as_deref(),
        Some("socket.1")
    );
    assert!(Comparison::inspect(&d, &p, false).is_err());
    p.accept(
        &d,
        p.revision(),
        &Command::Attach {
            id: 1,
            wire: Jumper {
                ends: ["bb.A1".into(), "socket.post1".into()],
                bends: vec![],
                rgb: [0; 3],
            },
        },
    )
    .unwrap();
    assert!(before.probe(pin, &d, &p).is_err());
    assert!(
        Comparison::inspect(&d, &p, true)
            .unwrap()
            .findings
            .is_empty()
    );
    p.accept(
        &d,
        p.revision(),
        &Command::Reconnect {
            id: 1,
            tip: Tip::End,
            hole: "socket.post2".into(),
        },
    )
    .unwrap();
    let moved = Comparison::inspect(&d, &p, true).unwrap();
    assert!(
        moved
            .findings
            .iter()
            .any(|e| e.kind == Fault::UnassignedContact)
    );
}
