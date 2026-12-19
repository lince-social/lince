//! Ailuros 05 · replacing the left drive pod, with the power off.
//!
//! 05 "Describe the fasteners, latch travel, keys, contact surfaces and tools at each connection.
//! Record insertion direction, allowable play and the ordered steps to release a part. Check the
//! path of the tool, fingers, plug and leaving part at each step", its Evidence "Try a keyed
//! reversal, a blocked screw and a cable caught midway through removal. Resolve each issue,
//! repeat the swap and reopen. Confirm the untouched pod retains its identity, position and
//! service history", and the half of "Give 19 the assembly sequence, required tools and
//! replaceable units" that the plan holds.
//!
//! The base, millimetres in the assembly frame, z up: the chassis floor's top at z = 0; the left
//! pod a 30 × 30 × 40 block centred at (0, 60), seated on the floor between two bay walls and
//! inserted downwards; the right pod its mirror at y = −60. Screw S1 at (10, 70) holds the left
//! pod; the PH1 driver comes down onto its head at z = 40 from z = 60. Every expected travel below is read
//! off these numbers by hand.

use lince_journal::model::{Edit as StoreEdit, ModelStore};
use lince_scene::doc::mount::Installation;
use lince_scene::doc::{
    Coordinate, Definition, DefinitionKind, DocOp, Document, Occurrence, Placement, Pose,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use lince_world::service::{
    Action, Blocked, Connection, Error, Fastener, Key, Mover, Release, ServicePlan, Shape, Step,
};

const NOMINAL_MM: f64 = 0.001;

struct Base {
    chassis: SlotId,
    left: SlotId,
    right: SlotId,
    bracket: SlotId,
    cable: SlotId,
    driver: SlotId,
    finger: SlotId,
}

impl Base {
    fn new() -> Base {
        Base {
            chassis: SlotId::generate(),
            left: SlotId::generate(),
            right: SlotId::generate(),
            bracket: SlotId::generate(),
            cable: SlotId::generate(),
            driver: SlotId::generate(),
            finger: SlotId::generate(),
        }
    }

    fn shape(path: Vec<SlotId>, centre_mm: [f64; 3], size_mm: [f64; 3]) -> Shape {
        Shape {
            occurrence: path,
            centre_mm,
            size_mm,
        }
    }

    fn left_pod(&self) -> Shape {
        Base::shape(vec![self.left], [0., 60., 20.], [30., 30., 40.])
    }

    /// The fixed things around the left pod, with the bracket at `bracket_y` and the motor cable
    /// across the pod's way out at z = 70 to 74.
    fn obstacles(&self, bracket_y: f64) -> Vec<Shape> {
        vec![
            Base::shape(vec![self.chassis], [0., 0., -2.5], [200., 200., 5.]),
            // The bay walls touch the pod's faces at x = ±15: contact, not interference.
            Base::shape(
                vec![self.chassis, SlotId(lince_scene::pid::Pid(1))],
                [-17., 60., 20.],
                [4., 30., 40.],
            ),
            Base::shape(
                vec![self.chassis, SlotId(lince_scene::pid::Pid(2))],
                [17., 60., 20.],
                [4., 30., 40.],
            ),
            self.left_pod(),
            Base::shape(vec![self.right], [0., -60., 20.], [30., 30., 40.]),
            Base::shape(
                vec![self.chassis, self.bracket],
                [10., bracket_y, 50.],
                [10., 10., 4.],
            ),
            Base::shape(vec![self.cable], [0., 60., 72.], [60., 4., 4.]),
        ]
    }

    fn connection(&self) -> Connection {
        Connection {
            a: vec![self.chassis],
            b: vec![self.left],
            fasteners: vec![Fastener {
                name: "S1".into(),
                kind: "M3 × 8 pan head".into(),
                tool: "PH1 driver".into(),
            }],
            latch_travel_mm: Some(3.),
            key: Some(Key {
                name: "pod key".into(),
                at_deg: 0.,
            }),
            contact_surfaces: vec!["pod floor".into(), "bay walls".into()],
            insertion: [0., 0., -1.],
            play_mm: 0.1,
        }
    }

    fn unscrew(&self) -> Step {
        Step {
            action: Action::Unscrew {
                fastener: "S1".into(),
            },
            mover: Mover::Tool {
                name: "PH1 driver".into(),
            },
            // A 3 mm shaft from z = 60 up to 140 over S1 at (10, 70), coming down 20 mm onto the
            // screw head at z = 40.
            shape: Base::shape(vec![self.driver], [10., 70., 100.], [3., 3., 80.]),
            travel_mm: [0., 0., -20.],
        }
    }

    /// A finger pressing the latch on the pod's front face (y = 45) by its 3 mm of travel: it
    /// ends touching the face.
    fn press(&self) -> Step {
        Step {
            action: Action::ReleaseLatch,
            mover: Mover::Finger,
            shape: Base::shape(vec![self.finger], [-8., 38., 20.], [8., 8., 20.]),
            travel_mm: [0., 3., 0.],
        }
    }

    fn unplug(&self) -> Step {
        Step {
            action: Action::Unplug {
                port: "motor".into(),
            },
            mover: Mover::Plug {
                port: "motor".into(),
            },
            shape: Base::shape(vec![self.cable], [0., 60., 72.], [60., 4., 4.]),
            travel_mm: [0., -100., 0.],
        }
    }

    fn withdraw(&self) -> Step {
        Step {
            action: Action::Withdraw,
            mover: Mover::Part,
            shape: self.left_pod(),
            travel_mm: [0., 0., 60.],
        }
    }

    fn plan(&self, bracket_y: f64, steps: Vec<Step>) -> ServicePlan {
        let mut plan = ServicePlan::new(vec![self.connection()], self.obstacles(bracket_y));
        plan.releases.push(Release {
            part: vec![self.left],
            connection: 0,
            steps,
        });
        plan
    }
}

/// The base's placements in the journal: the chassis at the origin, a pod each side, each pod
/// with its serialized unit fitted.
fn journal(root: &std::path::Path, base: &Base) {
    let part = |name: &str| Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: Default::default(),
    };
    let mut ops = Vec::new();
    for (slot, name, at, parent) in [
        (base.chassis, "chassis", [0., 0., 0.], None),
        (base.left, "drive pod", [0., 0.06, 0.], Some(base.chassis)),
        (base.right, "drive pod", [0., -0.06, 0.], Some(base.chassis)),
    ] {
        let key = RevisionId::generate();
        ops.push(DocOp::Define {
            key,
            definition: part(name),
        });
        let mut placement = Placement::new(key, Pose::at(at.map(Coordinate::binary)));
        placement.parent = parent;
        ops.push(DocOp::Place { slot, placement });
    }
    for (slot, unit) in [(base.left, "pod-7"), (base.right, "pod-3")] {
        ops.push(DocOp::Install {
            slot,
            from: None,
            to: Some(Installation {
                unit: Text::from(unit),
                from: 1,
                to: None,
                calibration: None,
            }),
        });
    }
    let mut store = ModelStore::create_dir(&root.join("model"), Document::new()).expect("a store");
    store
        .accept(&StoreEdit {
            request: Text::from("assemble the base"),
            actor: None,
            ops,
        })
        .expect("assembled");
    store.snapshot().expect("snapshot");
}

/// Swaps the left pod's unit for `unit` at instant `at`, in the journal.
fn swap(root: &std::path::Path, base: &Base, unit: &str, at: u64) {
    let (mut store, _) = ModelStore::open_dir(&root.join("model")).expect("the store");
    let fitted = store.document().placements[&base.left]
        .installation
        .clone()
        .expect("a unit is fitted");
    store
        .accept(&StoreEdit {
            request: Text::from(format!("swap to {unit}")),
            actor: None,
            ops: vec![DocOp::Install {
                slot: base.left,
                from: Some(fitted),
                to: Some(Installation {
                    unit: Text::from(unit),
                    from: at,
                    to: None,
                    calibration: None,
                }),
            }],
        })
        .expect("swapped");
    store.snapshot().expect("snapshot");
}

#[test]
fn the_left_pod_is_released_in_order_past_a_blocked_screw_and_a_caught_cable() {
    let base = Base::new();
    let connection = base.connection();

    // A keyed reversal: the pod offered turned half round is refused by name; at its key's
    // turn it enters.
    assert_eq!(
        connection.admits(180.),
        Err(Error::Keyed {
            key: "pod key".into(),
            at_deg: 0.,
            offered_deg: 180.,
        })
    );
    assert_eq!(
        connection.admits(180.).unwrap_err().to_string(),
        "key pod key admits the part at 0° only, not at 180°"
    );
    assert_eq!(connection.admits(360.), Ok(()));

    // Out of order: pulled while S1 holds it, or S1 turned with the wrong tool.
    let early = base.plan(90., vec![base.withdraw()]);
    assert_eq!(
        early.check(0),
        Err(Blocked::Order {
            step: 0,
            why: "S1 still holds the part".into()
        })
    );
    let mut wrong = base.unscrew();
    wrong.mover = Mover::Tool {
        name: "T10 driver".into(),
    };
    let wrong_tool = base.plan(
        90.,
        vec![wrong, base.press(), base.unplug(), base.withdraw()],
    );
    assert!(matches!(
        wrong_tool.check(0),
        Err(Blocked::Order { step: 0, ref why }) if why.starts_with("S1 needs the PH1 driver")
    ));
    // Pulled with the latch still shut, or the latch pressed only 2 of its 3 mm.
    let latched = base.plan(90., vec![base.unscrew(), base.unplug(), base.withdraw()]);
    assert_eq!(
        latched.check(0),
        Err(Blocked::Order {
            step: 2,
            why: "the latch still holds the part".into()
        })
    );
    let mut short = base.press();
    short.travel_mm = [0., 2., 0.];
    let pressed = base.plan(
        90.,
        vec![base.unscrew(), short, base.unplug(), base.withdraw()],
    );
    assert_eq!(
        pressed.check(0),
        Err(Blocked::Order {
            step: 1,
            why: "the latch needs 3 mm, the step moves 2 mm".into()
        })
    );
    // Pulled sideways instead of against its insertion.
    let mut sideways = base.withdraw();
    sideways.travel_mm = [0., 60., 0.];
    let pulled = base.plan(
        90.,
        vec![base.unscrew(), base.press(), base.unplug(), sideways],
    );
    assert!(matches!(
        pulled.check(0),
        Err(Blocked::Order { step: 3, .. })
    ));

    // A blocked screw: the bracket over S1 spans z = 48 to 52, so the driver coming down from
    // z = 60 meets it after 8 mm, on the bracket's occurrence.
    let blocked = base.plan(
        70.,
        vec![base.unscrew(), base.press(), base.unplug(), base.withdraw()],
    );
    let Err(Blocked::Path {
        step,
        travel_mm,
        contact,
    }) = blocked.check(0)
    else {
        panic!("the bracket must block the driver");
    };
    assert_eq!(step, 0);
    assert!((travel_mm - 8.).abs() <= NOMINAL_MM, "{travel_mm}");
    assert_eq!(contact.witness[0].occurrence, vec![base.driver]);
    assert_eq!(
        contact.witness[1].occurrence,
        vec![base.chassis, base.bracket]
    );

    // Moved clear of the screw (y = 85 to 95), the bracket no longer blocks the driver. Without
    // unplugging, the pod rising from its top at z = 40 is caught by the cable at z = 70: 30 mm
    // into a 60 mm withdrawal.
    let caught = base.plan(90., vec![base.unscrew(), base.press(), base.withdraw()]);
    let Err(Blocked::Path {
        step,
        travel_mm,
        contact,
    }) = caught.check(0)
    else {
        panic!("the cable must catch the pod");
    };
    assert_eq!(step, 2);
    assert!((travel_mm - 30.).abs() <= NOMINAL_MM, "{travel_mm}");
    assert_eq!(contact.witness[0].occurrence, vec![base.left]);
    assert_eq!(contact.witness[1].occurrence, vec![base.cable]);

    // Resolved: the bracket moved, the cable unplugged and carried 100 mm aside first. The pod
    // slides out along the bay walls it touches, which is contact, not a collision.
    let resolved = base.plan(
        90.,
        vec![base.unscrew(), base.press(), base.unplug(), base.withdraw()],
    );
    let kept = resolved.check(0).expect("the release goes through");
    assert_eq!(kept.len(), 4);
    assert!(
        kept[1].gap_mm.abs() <= NOMINAL_MM,
        "the finger ends on the face: {}",
        kept[1].gap_mm
    );
    assert!(
        kept[3].gap_mm.abs() <= NOMINAL_MM,
        "the walls touch: {}",
        kept[3].gap_mm
    );

    // For 19: the sequence, its tools and the replaceable unit.
    assert_eq!(
        resolved.sequence(0),
        vec![
            "unscrew S1 with the PH1 driver",
            "release the latch",
            "unplug motor",
            "withdraw the part"
        ]
    );
    assert_eq!(
        resolved.tools().into_iter().collect::<Vec<_>>(),
        vec!["PH1 driver".to_owned()]
    );
    assert_eq!(resolved.replaceable_units(), vec![vec![base.left]]);

    // Saved under assembly/ and reopened from the file: the same plan, checked the same way.
    let root = tempfile::tempdir().expect("a scratch package");
    let root = root.path();
    let path = resolved.save(root, "drive-base").expect("saved");
    assert_eq!(path, root.join("assembly").join("drive-base.service.json"));
    let reopened = ServicePlan::open(root, "drive-base").expect("reopened");
    assert_eq!(reopened, resolved);
    assert_eq!(reopened.check(0), resolved.check(0));
    for name in ["../x", "Drive", "", "a/b"] {
        assert!(resolved.save(root, name).is_err(), "{name:?}");
    }
    let mut tampered: serde_json::Value =
        serde_json::from_slice(&resolved.to_json()).expect("JSON");
    tampered["connections"][0]["insertion"] = serde_json::json!([0., 0., -2.]);
    assert!(matches!(
        ServicePlan::from_json(&serde_json::to_vec(&tampered).expect("JSON")),
        Err(Error::Malformed(_))
    ));

    // Swap the left pod twice in the journal and reopen: the untouched right pod keeps its
    // identity, its position and its unit's interval.
    journal(root, &base);
    let right_before = {
        let (store, _) = ModelStore::open_dir(&root.join("model")).expect("the store");
        let doc = store.document();
        (
            doc.placements[&base.right].clone(),
            doc.resolve(&Occurrence::top(base.right))
                .expect("the right pod")
                .pose,
        )
    };
    swap(root, &base, "pod-9", 5);
    swap(root, &base, "pod-11", 9);
    let (store, opened) = ModelStore::open_dir(&root.join("model")).expect("reopened");
    assert!(opened.notices.is_empty(), "{:?}", opened.notices);
    let doc = store.document();
    assert_eq!(doc.installed_at("pod-11"), Some(base.left));
    assert_eq!(doc.installed_at("pod-9"), None);
    assert_eq!(doc.installed_at("pod-7"), None);
    assert_eq!(doc.installed_at("pod-3"), Some(base.right));
    assert_eq!(doc.placements[&base.right], right_before.0);
    assert_eq!(
        doc.resolve(&Occurrence::top(base.right))
            .expect("the right pod")
            .pose,
        right_before.1
    );
    let interval = doc.placements[&base.right]
        .installation
        .clone()
        .expect("the right pod's unit");
    assert_eq!((interval.from, interval.to), (1, None));
}
