use lince_ecad::{Pin, prototype::*, wiring::*};

#[test]
fn reseat_then_break_and_bridge_independent_signal_and_return() {
    let (d, mut p) = wiring_bench().unwrap();
    let pin = Pin {
        instance: 1,
        terminal: 11,
    };
    let before = Comparison::inspect(&d, &p, true).unwrap();
    let location = before.probe(pin, &d, &p).unwrap();
    assert_eq!(location.pin, pin);
    assert_eq!(location.pad, "P1");
    assert_eq!(location.contact.as_deref(), Some("bb.E2"));
    assert!(!before.findings.is_empty());

    let apply = |p: &mut Prototype, cmd| {
        p.accept(&d, p.revision(), &cmd).unwrap();
        Comparison::inspect(&d, p, true).unwrap()
    };
    let seated = apply(
        &mut p,
        Command::Seat {
            instance: 1,
            pose: Seat {
                anchor_terminal: 11,
                anchor_hole: "bb.E1".into(),
                quarter_turns: 0,
            },
        },
    );
    assert!(seated.findings.is_empty());
    assert_eq!(
        seated.probe(pin, &d, &p).unwrap().contact.as_deref(),
        Some("bb.E1")
    );
    let reconnect = |hole: &str| Command::Reconnect {
        id: 2,
        tip: Tip::End,
        hole: hole.into(),
    };
    let broken = apply(&mut p, reconnect("bb.A3"));
    assert_eq!(broken.findings.len(), 1);
    let open = &broken.findings[0];
    assert_eq!(open.kind, Fault::Open);
    assert_eq!(
        open.locations.iter().map(|l| l.pin).collect::<Vec<_>>(),
        [1, 2].map(|instance| Pin {
            instance,
            terminal: 12
        })
    );
    assert!(apply(&mut p, reconnect("socket.post2")).findings.is_empty());

    let bridged = apply(
        &mut p,
        Command::Attach {
            id: 3,
            wire: Jumper {
                ends: ["bb.B1".into(), "bb.B2".into()],
                bends: vec![],
                rgb: [0; 3],
            },
        },
    );
    assert_eq!(bridged.findings.len(), 1);
    let short = &bridged.findings[0];
    assert_eq!(short.kind, Fault::Short);
    let names: std::collections::BTreeSet<_> = short
        .locations
        .iter()
        .map(|l| d.design().nets[&l.expected.unwrap()].name.as_str())
        .collect();
    assert_eq!(names, ["RETURN", "SIGNAL"].into());
    assert!(apply(&mut p, Command::Detach { id: 3 }).findings.is_empty());
}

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
