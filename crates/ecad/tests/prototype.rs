use lince_ecad::{Document, Pin, prototype::*};

fn pin(instance: u64, terminal: u64) -> Pin {
    Pin { instance, terminal }
}
fn seat(instance: u64, h: &str, q: u8) -> Command {
    Command::Seat {
        instance,
        pose: Seat {
            anchor_terminal: 11,
            anchor_hole: h.into(),
            quarter_turns: q,
        },
    }
}
fn wire(id: u64, a: &str, b: &str, bends: Vec<[i64; 2]>) -> Command {
    Command::Attach {
        id,
        wire: Jumper {
            ends: [a.into(), b.into()],
            bends,
            rgb: [1, 2, 3],
        },
    }
}
fn apply(p: &mut Prototype, d: &Document, c: &Command) -> Undo {
    p.accept(d, p.revision(), c).unwrap()
}

#[test]
fn independently_named_strips_rails_gap_and_pads() {
    let d = demo_document().unwrap();
    let p = Prototype::new(75, &d);
    let t = p.topology(&d).unwrap();
    assert_eq!(t.hole_net.len(), 62);
    assert_eq!(t.nets.len(), 22);
    let expected = [
        (
            "bb.left1",
            vec!["bb.A1", "bb.B1", "bb.C1", "bb.D1", "bb.E1"],
        ),
        (
            "bb.right1",
            vec!["bb.F1", "bb.G1", "bb.H1", "bb.I1", "bb.J1"],
        ),
        (
            "bb.left2",
            vec!["bb.A2", "bb.B2", "bb.C2", "bb.D2", "bb.E2"],
        ),
        ("bb.plus.upper", vec!["bb.plus1", "bb.plus2"]),
        ("bb.plus.lower", vec!["bb.plus3", "bb.plus4"]),
        ("socket.1", vec!["socket.1", "socket.post1"]),
        ("perf.A1", vec!["perf.A1"]),
        ("perf.B1", vec!["perf.B1"]),
    ];
    for (group, contacts) in expected {
        let id = t.hole_net[contacts[0]];
        assert_eq!(t.nets[&id].name, group);
        let actual: Vec<_> = t
            .hole_net
            .iter()
            .filter_map(|(k, n)| (*n == id).then_some(k.as_str()))
            .collect();
        assert_eq!(actual, contacts);
    }
    let layout = Layout::bench();
    assert_eq!(layout.snap([0, 1], 10).unwrap(), "bb.A1");
    assert!(layout.snap([PITCH / 2, 0], PITCH).is_err());
}

#[test]
fn rotated_package_partial_insertion_and_pin_identity() {
    let mut d = demo_document().unwrap();
    let mut p = Prototype::new(1, &d);
    let cmd = seat(1, "bb.E1", 0);
    let expected = [(11, "bb.E1"), (12, "bb.E2"), (13, "bb.F2"), (14, "bb.F1")];
    let proposal = p.preview(&d, 1, &cmd).unwrap();
    assert_eq!(proposal.changes.len(), 4);
    assert!(p.seats().is_empty());
    apply(&mut p, &d, &cmd);
    for (terminal, h) in expected {
        assert_eq!(p.topology(&d).unwrap().pin_hole[&pin(1, terminal)], h);
    }
    let selection = d.design().select(pin(1, 11)).unwrap();
    assert_eq!(
        (
            selection.symbol_pin,
            selection.footprint_pad,
            selection.model_pin,
            selection.net
        ),
        ("1", "P1", Some("T1"), Some(1))
    );
    let v = p.save().unwrap();
    for bad in [
        seat(2, "bb.E1", 0),
        seat(1, "bb.E4", 0),
        seat(1, "bb.E1", 4),
        seat(1, "socket.post1", 0),
    ] {
        assert!(
            p.preview(&d, p.revision(), &bad).is_err(),
            "preview admitted {bad:?}"
        );
        assert!(
            p.accept(&d, p.revision(), &bad).is_err(),
            "accept admitted {bad:?}"
        );
        assert_eq!(p.save().unwrap(), v, "a refused seat changed the board");
    }
    apply(&mut p, &d, &seat(1, "socket.3", 2));
    let top = p.topology(&d).unwrap();
    for (terminal, h) in [
        (11, "socket.3"),
        (12, "socket.4"),
        (13, "socket.1"),
        (14, "socket.2"),
    ] {
        assert_eq!(top.pin_hole[&pin(1, terminal)], h);
    }
    assert!(top.nets[&top.hole_net["bb.E1"]].pins.is_empty());
    apply(&mut p, &d, &seat(2, "bb.E1", 0));
    let undo = apply(&mut p, &d, &Command::Unseat { instance: 1 });
    assert!(!p.topology(&d).unwrap().pin_hole.contains_key(&pin(1, 11)));
    p.undo(&d, &undo).unwrap();
    assert!(p.undo(&d, &undo).is_err());
    assert_eq!(p.topology(&d).unwrap().pin_hole[&pin(2, 11)], "bb.E1");
    let bytes = p.save().unwrap();
    let reopened = Prototype::reopen(&d, &bytes).unwrap();
    assert_eq!(reopened, p);
    d.edit(1, |_| Ok(())).unwrap();
    assert!(Prototype::reopen(&d, &bytes).is_err());
    assert!(p.topology(&d).is_err());
}

#[test]
fn rerouting_crossings_reconnecting_and_solder() {
    let d = demo_document().unwrap();
    let mut p = Prototype::new(7, &d);
    apply(&mut p, &d, &seat(1, "bb.E1", 0));
    apply(&mut p, &d, &seat(2, "socket.1", 0));
    apply(
        &mut p,
        &d,
        &wire(1, "bb.A1", "socket.post1", vec![[15 * PITCH, 0]]),
    );
    // Two insulated wires deliberately share an interior routing point.
    apply(
        &mut p,
        &d,
        &wire(2, "bb.A2", "socket.post2", vec![[15 * PITCH, 0]]),
    );
    let t = p.topology(&d).unwrap();
    let signal = t.hole_net["bb.A1"];
    assert_ne!(signal, t.hole_net["bb.A2"]);
    assert_eq!(t.nets[&signal].pins, d.design().nets[&1].pins);
    let reshape = Command::Reshape {
        id: 1,
        bends: vec![[3 * PITCH, 8 * PITCH], [18 * PITCH, 8 * PITCH]],
        rgb: [0, 255, 0],
    };
    apply(&mut p, &d, &reshape);
    assert_eq!(p.topology(&d).unwrap().hole_net, t.hole_net);
    assert!(p.accept(&d, 1, &reshape).is_err());
    let moved = Command::Reconnect {
        id: 1,
        tip: Tip::Start,
        hole: "bb.A3".into(),
    };
    let preview = p.preview(&d, p.revision(), &moved).unwrap();
    assert_eq!(preview.successors[&signal].len(), 2);
    apply(&mut p, &d, &moved);
    let t = p.topology(&d).unwrap();
    assert_ne!(t.hole_net["bb.E1"], t.hole_net["socket.1"]);
    assert_eq!(t.hole_net["bb.E3"], t.hole_net["socket.1"]);
    assert_eq!(d.design().nets[&1].pins.len(), 2);
    apply(&mut p, &d, &Command::Detach { id: 1 });
    let ends = ["perf.A1".to_string(), "perf.B1".to_string()];
    for connected in [true, false] {
        apply(
            &mut p,
            &d,
            &Command::Solder {
                ends: ends.clone(),
                connected,
            },
        );
        let t = p.topology(&d).unwrap();
        assert_eq!(t.hole_net["perf.A1"] == t.hole_net["perf.B1"], connected);
    }
    assert!(
        p.preview(
            &d,
            p.revision(),
            &Command::Solder {
                ends: ["perf.A1".into(), "perf.C2".into()],
                connected: true
            }
        )
        .is_err()
    );
}
