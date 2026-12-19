use super::*;
use crate::Document;
use crate::rules::{Limits, Rule, check};

fn b43() -> Document {
    Document::reopen(include_bytes!("../../tests/fixtures/b43.json")).expect("fixture B43 opens")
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

/// B43 with DRIVE unrouted, then routed one segment an edit; the undo of each edit kept.
fn routed() -> (Document, Vec<Design>) {
    let mut doc = b43();
    let revision = doc.revision();
    doc.edit(revision, |d| {
        unroute(d, B43_DRIVE);
        Ok(())
    })
    .expect("DRIVE is unrouted");
    let open = connectivity(doc.design(), B43_DRIVE).expect("connectivity");
    assert_eq!(open.unrouted(), 2, "three terminals, no copper");
    let mut undo = Vec::new();
    for segment in b43_drive_segments() {
        let revision = doc.revision();
        let before = doc
            .edit(revision, |d| route(d, &segment).map(|_| ()))
            .expect("the segment routes");
        undo.push(before);
    }
    (doc, undo)
}

/// Completion check 1: DRIVE routed through a via, its terminal cross-selected in the schematic,
/// on the board and in its package; one segment undone, the disconnection inspected.
#[test]
fn a_net_routed_through_a_via_is_cross_selected_and_undone() {
    let (mut doc, mut undo) = routed();
    let design = doc.design();
    let c = connectivity(design, B43_DRIVE).expect("connectivity");
    assert!(c.connected(), "{c:?}");
    assert_eq!(c.islands.len(), 1);
    let via = design
        .board
        .copper
        .values()
        .find(|cu| matches!(cu.shape, Shape::Via { .. }))
        .expect("the via");
    assert_eq!(
        via.net, B43_DRIVE,
        "the copper keeps the net of the schematic"
    );
    let report = check(&doc, limits(), &[]).expect("checked");
    assert!(report.passes(&doc, limits()), "{:?}", report.findings);

    // The indicator's anode, picked in each view, is one terminal.
    let d1 = pin(5, 1);
    let design = doc.design();
    assert_eq!(
        pick(design, &View::Schematic([20_000_000, 3_000_000]), 200_000),
        Some(d1)
    );
    let board = View::Board {
        at: [20_100_000, 10_000_000],
        side: Side::Bottom,
    };
    assert_eq!(pick(design, &board, 0), Some(d1));
    let package = View::Package {
        instance: 5,
        pad: "11".into(),
    };
    assert_eq!(pick(design, &package, 0), Some(d1));
    assert_eq!(
        pick(design, &View::Schematic([20_000_000, 9_000_000]), 200_000),
        None
    );
    let seen = cross_select(design, d1).expect("selected");
    assert_eq!(seen.package, "D1");
    assert_eq!(seen.footprint_pad, "11");
    assert_eq!(seen.net_name.as_deref(), Some("DRIVE"));
    assert_eq!(seen.schematic_at, [20_000_000, 3_000_000]);
    assert_eq!(seen.board_at, [20_000_000, 10_000_000]);
    assert_eq!(seen.copper.len(), 3, "both tracks and the via reach it");

    // Undo the last segment: the bottom track goes, the indicator and the connector stand alone.
    let revision = doc.revision();
    let previous = undo.pop().expect("the last segment's undo");
    doc.edit(revision, |d| {
        *d = previous;
        Ok(())
    })
    .expect("the undo applies");
    let c = connectivity(doc.design(), B43_DRIVE).expect("connectivity");
    assert_eq!(
        c.pins_by_island(),
        vec![vec![pin(4, 2)], vec![d1], vec![pin(6, 1)]]
    );
    assert_eq!(c.unrouted(), 2);
    let island = c
        .island_of(Object::Pin(pin(4, 2)))
        .expect("the driver's island");
    assert_eq!(
        island.len(),
        3,
        "the driver's pad, the top track and the via"
    );
    let alone = cross_select(doc.design(), d1).expect("selected");
    assert!(alone.copper.is_empty());
    let report = check(&doc, limits(), &[]).expect("checked");
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.rule == Rule::Open && f.objects.contains(&Object::Pin(d1))),
        "the check names the open: {:?}",
        report.findings
    );
}

#[test]
fn a_route_keeps_its_net_and_its_faces() {
    let mut doc = b43();
    let revision = doc.revision();
    doc.edit(revision, |d| {
        unroute(d, B43_DRIVE);
        Ok(())
    })
    .expect("unrouted");
    let mut design = doc.design().clone();
    let [first, _, last] = b43_drive_segments();
    // Not on a land of DRIVE.
    let stray = Route {
        from: [16_000_000, 12_000_000],
        ..first.clone()
    };
    assert!(route(&mut design, &stray).is_err());
    // From the top track's end straight onto the bottom face: no via.
    route(&mut design, &first).expect("the first segment");
    let before: Vec<Id> = design.board.copper.keys().copied().collect();
    assert!(route(&mut design, &last).is_err());
    let after: Vec<Id> = design.board.copper.keys().copied().collect();
    assert_eq!(after, before, "a refused route adds nothing");
    let through = Route {
        net: B43_DRIVE,
        from: [17_000_000, 10_000_000],
        steps: vec![
            Step::Via {
                diameter: 800_000,
                drill: 300_000,
            },
            Step::Track {
                to: [25_000_000, 10_000_000],
                side: Side::Bottom,
                width: 300_000,
            },
        ],
    };
    let ids = route(&mut design, &through).expect("through the via");
    assert_eq!(ids.len(), 2);
    assert!(ids.iter().all(|id| {
        design
            .board
            .copper
            .get(id)
            .is_some_and(|c| c.net == B43_DRIVE)
    }));
    let joined = connectivity(&design, B43_DRIVE).expect("joined");
    assert!(joined.connected());
}

/// Completion check 2: the routed net's resistance and current capacity as closed forms,
/// against the formulas worked by hand.
#[test]
fn the_inspector_gives_closed_forms() {
    let (doc, _) = routed();
    let forms = inspect(doc.design(), B43_DRIVE, &Stackup::FR4).expect("inspected");
    assert_eq!(forms.tracks.len(), 2);
    assert_eq!(forms.vias.len(), 1);
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * b.abs();
    assert!(near(forms.length_m, 0.010));
    // ρ L / (w t): 2 mm and 8 mm of 0.3 mm by 35 µm copper.
    let track = |l: f64| 1.724e-8 * l / (0.3e-3 * 35e-6);
    // The barrel: 25 µm plating in a 0.3 mm drill, 1.6 mm long.
    let barrel = PI * 25e-6 * (0.3e-3 - 25e-6);
    let via = 1.724e-8 * 1.6e-3 / barrel;
    assert!(near(forms.resistance, track(0.002) + track(0.008) + via));
    assert!((forms.resistance - 0.017696).abs() < 1e-6);
    // IPC-2221, external: 0.048 · 10^0.44 · (16.28 mil²)^0.725 ≈ 0.999 A for the tracks.
    let mil2: f64 = 25.4e-6 * 25.4e-6;
    let tracks = 0.048 * 10f64.powf(0.44) * (0.3e-3 * 35e-6 / mil2).powf(0.725);
    assert!(forms.capacity.is_some_and(|c| near(c, tracks)));
    assert!((tracks - 0.99907).abs() < 1e-4);
    assert!(forms.vias[0].capacity > tracks, "the barrel carries more");
    assert!(
        forms.tracks[0]
            .impedance
            .is_some_and(|z| (z - 127.02).abs() < 0.01)
    );
    assert_eq!(
        microstrip_impedance(5e-3, 1.6e-3, 35e-6, 4.5),
        None,
        "w/h past 2"
    );
    let timer = inspect(doc.design(), 4, &Stackup::FR4).expect("TIMER");
    assert_eq!(timer.tracks.len(), 1);
    assert!(timer.vias.is_empty());
}

#[test]
fn footprints_keep_their_terminals_and_the_outline() {
    let mut design = b43().design().clone();
    // J2's single terminal is the driver's first: the footprint keeps it.
    assign(&mut design, 6, 4).expect("pin 1 kept");
    assert_eq!(design.instances[&6].part, 4);
    // The threshold's four terminals do not fit a one-terminal part.
    assert!(assign(&mut design, 3, 6).is_err());
    assert_eq!(design.instances[&3].part, 3);
    place(&mut design, 6, [26_000_000, 0], 0).expect("inside the outline");
    assert_eq!(design.instances[&6].board_at, [26_000_000, 0]);
    // Its pads stand on x = 29.8 mm with a 0.5 mm radius: past the 30 mm edge.
    assert!(place(&mut design, 6, [29_800_000, 0], 0).is_err());
    assert!(place(&mut design, 6, [26_000_000, 0], 4).is_err());
}

/// 06 line 27: the copper reference resolves exactly as `track_resistance`; the synthetic strip of
/// `material_to_light` (10 mm × 1 mm × 10 µm, σ 13.8629436112 S/m at 20 °C) resolves to
/// 72,134.752 Ω with its revision and dimensions recorded; zero conductivity and a flat strip
/// are refused.
#[test]
fn a_conductor_resolves_from_its_accepted_property_and_keeps_copper_as_the_reference() {
    let copper = Conductor::copper(0.1, 0.25e-3, 35e-6).resolve().expect("copper");
    assert!((copper.ohms - track_resistance(0.1, 0.25e-3, 35e-6)).abs() < 1e-12);
    assert_eq!(copper.source, "annealed copper (IEC 60028)");

    let strip = Conductor {
        material: extract::Material::from_conductivity(13.862_943_611_2, 20.0, 0.0)
            .expect("a conductor"),
        source: "sense-strip@A".to_owned(),
        length_m: 10e-3,
        width_m: 1e-3,
        thickness_m: 10e-6,
        celsius: 20.0,
    };
    let resolved = strip.resolve().expect("the strip");
    assert!((resolved.ohms - 72_134.752).abs() <= 0.01, "{}", resolved.ohms);
    assert_eq!(resolved.source, "sense-strip@A");
    assert_eq!(resolved.dimensions, "10 mm long, 1 mm wide, 10 µm thick, at 20 °C");

    assert!(extract::Material::from_conductivity(0.0, 20.0, 0.0).is_err());
    let flat = Conductor {
        thickness_m: 0.0,
        ..strip
    };
    assert!(flat.resolve().is_err());
}
