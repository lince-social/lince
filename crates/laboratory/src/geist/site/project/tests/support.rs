//! Common synthetic inputs for the in-process checks and the installed Cell worker.
use super::*;

pub(super) fn observation(at: u64, cloud: &[[f64; 3]]) -> Operation {
    let source = Source::Cloud {
        samples: cloud
            .iter()
            .enumerate()
            .map(|(i, &at_m)| Sample {
                primitive: i as u64 + 1,
                at_m,
            })
            .collect(),
        voxel_m: 0.1,
        sigma_m: 0.01,
        appearance_only: false,
    };
    let pin = Capture {
        digest: source.fingerprint().unwrap(),
        camera: "custom feed".into(),
        domain: "test".into(),
        exposure_ns: [at, at + 1],
        offset_ns: 0,
        sync_error_ns: 0,
        received_ns: at + 2,
        calibration: 7,
        grant: 1,
        coverage_mm: [[0, 0], [10000, 10000]],
    };
    Operation::Observe(Box::new(Observation {
        pin,
        now_ns: at + 2,
        max_age_ns: 10,
        match_radius_m: 0.5,
        source,
    }))
}

pub(super) fn terrain() -> Terrain {
    Terrain {
        size: [10, 10],
        origin_m: [0., 0.],
        cell_m: 1.,
        heights_m: vec![0.; 100],
        protected: BTreeSet::new(),
        drainage: BTreeSet::new(),
        max_extra_drain_cells: 0,
        max_ponding_m: 20.,
    }
}

pub(super) fn world_with_stock(component: Component, grams: u64) -> World {
    let mut world = World::empty("private test", "east north up metres", 1);
    let loc = |name: &str, xy| Location {
        name: name.into(),
        east_north_mm: xy,
        capacity_g: 50_000_000,
        custodian: 7,
    };
    world.ledger = Some(
        Ledger::new(
            1,
            2,
            BTreeMap::from([
                (1, loc("stock", [500, 500])),
                (2, loc("destination", [4000, 3000])),
                (3, loc("residue", [8500, 8500])),
            ]),
            vec![Lot::single(42, "measured", 1, component, grams)],
        )
        .unwrap(),
    );
    world.terrain = Some(terrain());
    world
}

pub(super) fn frame_brief(world: &World) -> Brief {
    Brief {
        name: "custom footbridge support".into(),
        footprint: [5, 2],
        candidate_sites: vec![],
        rotate: true,
        elements: vec![Element {
            id: 14,
            name: "spine".into(),
            offset_mm: [0, 0, 0],
            size_mm: [4200, 100, 100],
            axis: 0,
            component: Component::Custom(17),
            grade: 1,
            after: BTreeSet::new(),
        }],
        bed: None,
        stock: vec![Billet {
            lot: 42,
            revision: digest(world.ledger.as_ref().unwrap().lot(42).unwrap()).unwrap(),
            section_mm: [100, 100],
            length_mm: 4500,
            allowance_mm: 0,
            defects_mm: vec![],
            grade: 1,
        }],
        max_rise_m: 0.1,
        max_ponding_m: 0.1,
        max_nodes: 100,
        max_alternatives: 3,
        kerf_mm: 4,
        trim_mm: 100,
        holder: 7,
        destination: 2,
        residue: 3,
        at_s: 1,
        transaction: 10,
        access_from: None,
        carry_g: None,
        select: None,
    }
}

pub(super) fn measured_billet() -> World {
    let mut world = world_with_stock(Component::Custom(17), 22_500);
    world.materials.insert(
        17,
        Material {
            name: "test stock".into(),
            density_kg_m3: [500., 500.],
            evidence: [1; 32],
            tolerance_g: 0,
        },
    );
    world
}

pub(super) fn pin(source: &Source, camera: &str, t: u64) -> Capture {
    Capture {
        digest: source.fingerprint().unwrap(),
        camera: camera.into(),
        domain: "field clock".into(),
        exposure_ns: [t, t + 1],
        offset_ns: 0,
        sync_error_ns: 0,
        received_ns: t + 2,
        calibration: 19,
        grant: 1,
        coverage_mm: [[0, 0], [10_000, 10_000]],
    }
}

pub(super) fn inventory() -> Inventory {
    let loc = |name: &str, xy| Location {
        name: name.into(),
        east_north_mm: xy,
        capacity_g: 50_000,
        custodian: 7,
    };
    Inventory {
        branch: 41,
        geometry: 27,
        materials: BTreeMap::from([(
            17,
            Material {
                name: "pressed reed".into(),
                density_kg_m3: [495., 505.],
                evidence: [14; 32],
                tolerance_g: 1,
            },
        )]),
        locations: BTreeMap::from([
            (1, loc("shelf", [2300, 1000])),
            (2, loc("assembly", [4500, 1000])),
            (3, loc("recovery", [9500, 9500])),
        ]),
        items: vec![],
        loose: vec![Lot::single(
            42,
            "weighed reed",
            1,
            Component::Custom(17),
            22_500,
        )],
    }
}

pub(super) fn harvest(scene: &World) -> PartBrief {
    let mut brief = frame_brief(scene);
    brief.stock.clear();
    brief.candidate_sites = vec![[0, 0]];
    brief.rotate = false;
    PartBrief {
        brief,
        donors: vec![PartBillet {
            part: 71,
            revision: 2,
            axis: 0,
            allowance_mm: 20,
            defects_mm: vec![],
            grade: 1,
        }],
    }
}

pub(super) fn rack_capture() -> Source {
    Source::Masked {
        source: Box::new(Source::Cloud {
            samples: vec![
                Sample {
                    primitive: 9001,
                    at_m: [0.05, 0.95, 0.],
                },
                Sample {
                    primitive: 9107,
                    at_m: [4.55, 1.05, 0.1],
                },
                Sample {
                    primitive: 111,
                    at_m: [2.3, 1., 0.05],
                },
                Sample {
                    primitive: 404,
                    at_m: [8., 9., 8.],
                },
            ],
            voxel_m: 0.002,
            sigma_m: 0.001,
            appearance_only: false,
        }),
        masks: vec![Membership {
            name: "pressed reed billet".into(),
            primitives: BTreeSet::from([9001, 9107, 111]),
        }],
    }
}

pub(super) fn rack_drawing() -> portable::Drawing {
    portable::Drawing {
        name: "rack position under load".into(),
        assumptions: "Absolute support command. Observations include a deflection estimate.".into(),
        readings: vec![
            ("load".into(), "kg".into(), 0., 100., 0.),
            ("deck".into(), "m".into(), 0., 10., 0.),
        ],
        actions: vec![
            ("height".into(), "m".into(), 0., 8., 0.),
            ("added load".into(), "kg".into(), 0., 2., 0.),
        ],
        dynamics: "x0+x3,x2+0.5".into(),
        step_ms: 10,
        horizon: 2,
        release: Some(1),
        events: vec![],
        targets: vec![("deck".into(), 1, 2, [3., 4.])],
        variants: BTreeMap::from([(
            "adjust".into(),
            // The solver visits assessor first. Both actors command their
            // own port zero, but only the caretaker has a site write grant.
            vec![
                portable::Rule {
                    actor: "caretaker".into(),
                    read: vec!["load".into()],
                    change: vec!["height".into()],
                    text: "x0/10+0.5".into(),
                    gate: false,
                },
                portable::Rule {
                    actor: "assessor".into(),
                    read: vec!["deck".into()],
                    change: vec!["added load".into()],
                    text: "1".into(),
                    gate: false,
                },
            ],
        )]),
    }
}
