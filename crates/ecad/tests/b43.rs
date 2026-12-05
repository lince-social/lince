use lince_ecad::{
    library::{Manifest, Mapping, catalogue_part, import},
    rules::{Limits, Object, Rule, Waiver, check},
    *,
};
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};

fn example() -> Document {
    Document::reopen(include_bytes!("fixtures/b43.json")).unwrap()
}
fn limits() -> Limits {
    Limits {
        clearance: 200_000,
        min_width: 200_000,
        min_drill: 250_000,
        min_ring: 100_000,
        edge: 300_000,
    }
}
fn pin(instance: Id, terminal: Id) -> Pin {
    Pin { instance, terminal }
}
#[test]
fn net_graph_and_reopen() {
    let mut doc = example();
    let expected = [
        ("VCC", vec![pin(1, 1), pin(3, 1)]),
        ("GND", vec![pin(1, 2), pin(3, 2), pin(5, 2)]),
        ("STIM", vec![pin(2, 1), pin(3, 3)]),
        ("TIMER", vec![pin(3, 4), pin(4, 1)]),
        ("DRIVE", vec![pin(4, 2), pin(5, 1), pin(6, 1)]),
    ];
    for (net, (label, pins)) in doc.design().nets.values().zip(expected) {
        assert_eq!(net.name, label);
        assert_eq!(net.pins.iter().copied().collect::<Vec<_>>(), pins);
    }
    let pin = pin(3, 4);
    let before = doc.design().select(pin).unwrap();
    assert_eq!(
        (
            before.symbol_pin,
            before.footprint_pad,
            before.model_pin,
            before.net
        ),
        ("4", "14", Some("T4"), Some(4))
    );
    assert_eq!(
        before,
        Document::reopen(&doc.save().unwrap())
            .unwrap()
            .design()
            .select(pin)
            .unwrap()
    );
    let undo = doc
        .edit(1, |d| {
            d.disconnect(pin);
            Ok(())
        })
        .unwrap();
    assert!(doc.design().select(pin).unwrap().net.is_none());
    assert!(doc.edit(1, |d| d.connect(pin, 4)).is_err());
    doc.edit(2, |d| {
        *d = undo;
        Ok(())
    })
    .unwrap();
    assert_eq!(doc.design().select(pin).unwrap().net, Some(4));
}
#[test]
fn repair_has_named_sources_and_revision() {
    let mut doc = example();
    assert!(check(&doc, limits(), &[]).unwrap().passes(&doc, limits()));
    let undo = doc
        .edit(1, |d| {
            d.disconnect(pin(3, 1));
            d.board.copper.remove(&6); // through via
            d.board.copper.insert(
                12,
                Copper {
                    net: 3,
                    at: [8_000_000, 2_000_000],
                    shape: Shape::Track {
                        end: [8_000_000, 4_000_000],
                        width: 150_000,
                        side: Side::Top,
                    },
                },
            );
            d.board.copper.insert(
                13,
                Copper {
                    net: 4,
                    at: [3_500_000, 2_350_000],
                    shape: Shape::Via {
                        diameter: 200_000,
                        drill: 150_000,
                    },
                },
            );
            d.board.copper.insert(
                14,
                Copper {
                    net: 4,
                    at: [0, 0],
                    shape: Shape::Via {
                        diameter: 200_000,
                        drill: 150_000,
                    },
                },
            );
            Ok(())
        })
        .unwrap();
    let report = check(&doc, limits(), &[]).unwrap();
    for rule in [
        Rule::MissingSupply,
        Rule::Short,
        Rule::Open,
        Rule::Width,
        Rule::AnnularRing,
        Rule::Drill,
        Rule::Clearance,
        Rule::Edge,
    ] {
        assert!(report.findings.iter().any(|f| f.rule == rule), "{rule:?}");
    }
    let missing = report
        .findings
        .iter()
        .find(|f| f.rule == Rule::MissingSupply)
        .unwrap();
    assert_eq!(missing.objects, [Object::Pin(pin(3, 1))]);
    let waiver = Waiver {
        document: 43,
        revision: 2,
        rule: missing.rule,
        objects: missing.objects.clone(),
        limits: limits(),
        reason: "reviewed fixture fault".into(),
    };
    let checked = check(&doc, limits(), std::slice::from_ref(&waiver)).unwrap();
    assert!(
        checked
            .findings
            .iter()
            .any(|f| f.waiver == Some(waiver.reason.clone()))
    );
    doc.edit(2, |d| {
        *d = undo;
        Ok(())
    })
    .unwrap();
    assert!(!report.passes(&doc, limits()));
    assert!(
        check(&doc, limits(), &[waiver])
            .unwrap()
            .passes(&doc, limits())
    );
}
#[tokio::test]
async fn catalogue_matches_accepted_library() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("parts.sqlite");
    let opts = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true);
    let mut db = SqliteConnection::connect_with(&opts).await.unwrap();
    sqlx::raw_sql(include_str!("fixtures/catalogue.sql"))
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    for p in example().design().parts.values() {
        let part = catalogue_part(&path, "B43", "1", &p.symbol).await.unwrap();
        assert_eq!(
            serde_json::to_value(part).unwrap(),
            serde_json::to_value(p).unwrap()
        );
    }
}
#[test]
fn unmapped_and_unsupported_imports() {
    let mut m = Manifest {
        library: "B43".into(),
        revision: "1".into(),
        symbol: "A".into(),
        footprint: "F".into(),
        license: "MIT".into(),
        mappings: vec![Mapping {
            terminal: 1,
            pin: "a".into(),
            pad: "b".into(),
            role: Role::Passive,
            required: true,
            model_pin: None,
        }],
    };
    let s =
        r#"(kicad_symbol_lib (symbol "A" (pin passive line (at 0 0 0) (name "A") (number "a"))))"#;
    let f = r#"(footprint "F" (pad "b" smd circle (at 0 0) (size 1 1) (layers "F.Cu")))"#;
    assert!(import(&m, s, f).is_ok());
    assert!(import(&m, s, &f.replace("circle", "custom")).is_err());
    m.mappings[0].pad = "missing".into();
    assert!(import(&m, s, f).is_err());
}
#[test]
fn missing_reference_driver_conflict_and_unconnected_required() {
    let mut doc = example();
    doc.edit(1, |d| {
        d.disconnect(pin(3, 2));
        d.disconnect(pin(6, 1));
        d.connect(pin(3, 4), 3)
    })
    .unwrap();
    let r = check(&doc, limits(), &[]).unwrap();
    for rule in [
        Rule::MissingReference,
        Rule::RequiredPin,
        Rule::ConflictingDrivers,
    ] {
        assert!(r.findings.iter().any(|f| f.rule == rule));
    }
}

#[test]
fn repair_marker_follows_intersection_and_far_edge() {
    let mut d = example();
    d.edit(1, |d| {
        d.board.copper.insert(
            91,
            Copper {
                net: 4,
                at: [8_000_000, 2_500_000],
                shape: Shape::Track {
                    end: [8_000_000, -100_000],
                    width: 200_000,
                    side: Side::Top,
                },
            },
        );
        Ok(())
    })
    .unwrap();
    let r = check(&d, limits(), &[]).unwrap();
    assert!(r.findings.iter().any(|f| f.rule == Rule::Short
        && f.objects == [Object::Copper(1), Object::Copper(91)]
        && f.location == [8_000_000, 2_000_000]));
    assert!(r.findings.iter().any(|f| f.rule == Rule::Edge
        && f.objects == [Object::Copper(91)]
        && f.location == [8_000_000, -100_000]));
}

#[test]
#[ignore = "isolated release timing on the target workstation"]
fn b43_frame_budget() {
    let source = example();
    for copies in [1, 10] {
        let mut d = source.design().clone();
        for copy in 1..copies {
            let offset = copy * 100;
            let shift = copy as i64 * 30_000_000;
            for (&k, i) in &source.design().instances {
                let mut i = i.clone();
                i.board_at[0] += shift;
                d.instances.insert(k + offset, i);
            }
            for (&k, n) in &source.design().nets {
                let mut n = n.clone();
                n.pins = n
                    .pins
                    .into_iter()
                    .map(|p| pin(p.instance + offset, p.terminal))
                    .collect();
                d.nets.insert(k + offset, n);
            }
            for (&k, c) in &source.design().board.copper {
                let mut c = c.clone();
                c.at[0] += shift;
                c.net += offset;
                if let Shape::Track { end, .. } = &mut c.shape {
                    end[0] += shift;
                }
                d.board.copper.insert(k + offset, c);
            }
        }
        d.board.max[0] = copies as i64 * 30_000_000;
        let doc = Document::new(500, d).unwrap();
        let start = std::time::Instant::now();
        let r = check(&doc, limits(), &[]).unwrap();
        let elapsed = start.elapsed();
        assert!(r.passes(&doc, limits()));
        eprintln!("B43 copies={copies} elapsed={elapsed:?}");
        if copies == 1 {
            assert!(elapsed < std::time::Duration::from_micros(16_667));
        }
    }
}
