//! Import the licensed 113 model into a revision-pinned external worker and compare DC outputs.
//!
//! The op amp is `Amplifiers`/`OPA2-DIP8` at revision 2 of the newest parts library a person
//! opened in Ailuros Project that holds it ([`crate::driver::parts::copies`]); Lince ships no
//! sample library, so with none opened the reference says what to open.
use lince_ecad::{
    Document, Pin,
    catalogue::{self, ArtifactKind},
    prototype::{Command, Jumper, Prototype, Seat, Tip, demo_document},
};
use lince_laboratory::{
    opamp::{self, SOURCE},
    opamp_dc::{Fixture, METHOD},
};
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, JobResult, Launcher, Limits, Outcome, Request,
    Requirement, SealedBlob,
};
use std::collections::{BTreeMap, BTreeSet};

const DRIVES: [(&str, &str, f64); 6] = [
    ("socket.post1", "bb.A2", 10e-6),
    ("socket.post2", "bb.A3", 30e-6),
    ("socket.post3", "bb.J4", 10e-6),
    ("socket.post4", "bb.J3", 20e-6),
    ("perf.A1", "bb.A4", -5.),
    ("perf.A2", "bb.J1", 5.),
];

/// The op amp of the newest opened library that holds it.
async fn opened_opamp() -> Result<catalogue::Package, String> {
    for copy in crate::driver::parts::copies().iter().rev() {
        let mut library = copy.open().await?;
        let fetched = library.fetch("Amplifiers", "OPA2-DIP8").await;
        library.close().await?;
        if let Ok(fetched) = fetched {
            return Ok(fetched.package());
        }
    }
    Err(format!(
        "no opened parts library holds Amplifiers OPA2-DIP8: {}",
        crate::driver::parts::NONE_OPENED
    ))
}

pub(super) fn load() -> Result<(Document, Prototype), String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let package = rt.block_on(opened_opamp())?;
    if package.entry.revision.as_deref() != Some("2")
        || package
            .file(ArtifactKind::Simulation)
            .is_none_or(|file| file.bytes.as_slice() != SOURCE)
    {
        return Err("OPA2 rev 2 model missing, changed or unavailable for local use".into());
    }
    let part = package.part()?;
    let (&anchor_terminal, _) = part
        .terminals
        .iter()
        .find(|(_, t)| t.pad == "1")
        .ok_or("missing physical pin 1")?;
    let mut design = demo_document()?.design().clone();
    design.parts.clear();
    design.nets.clear();
    let mut u1 = design.instances.remove(&1).ok_or("missing U1")?;
    design.instances.clear();
    u1.part = 130;
    catalogue::place(&mut design, 130, part, 1, u1)?;
    let doc = Document::new(130, design)?;
    let mut p = Prototype::new(130, &doc);
    p.accept(
        &doc,
        p.revision(),
        &Command::Seat {
            instance: 1,
            pose: Seat {
                anchor_terminal,
                anchor_hole: "bb.E1".into(),
                quarter_turns: 0,
            },
        },
    )?;
    for (id, (post, hole, _)) in DRIVES.into_iter().enumerate() {
        p.accept(
            &doc,
            p.revision(),
            &Command::Attach {
                id: id as u64 + 1,
                wire: Jumper {
                    ends: [post.into(), hole.into()],
                    bends: vec![],
                    rgb: [36, 110, 155],
                },
            },
        )?;
    }
    Ok((doc, p))
}

/// Route the two stimuli to opposite contact rows via free holes, leaving the
/// original jumpers and package identities intact. Publish both edits together.
pub(super) fn wire(doc: &Document, p: &mut Prototype, swapped: bool) -> Result<(), String> {
    let mut next = p.clone();
    let holes = if swapped {
        ["bb.B3", "bb.B2"]
    } else {
        ["bb.A2", "bb.A3"]
    };
    for (id, hole) in [1, 2].into_iter().zip(holes) {
        next.accept(
            doc,
            next.revision(),
            &Command::Reconnect {
                id,
                tip: Tip::End,
                hole: hole.into(),
            },
        )?;
    }
    *p = next;
    Ok(())
}

pub fn run(swapped: bool) -> Result<(String, String), String> {
    let (d, mut p) = load()?;
    if swapped {
        wire(&d, &mut p, true)?;
    }
    probe(&d, &p)
}

pub(super) fn probe(doc: &Document, prototype: &Prototype) -> Result<(String, String), String> {
    let topology = prototype.topology(doc)?;
    let mut stimuli = BTreeMap::new();
    for (post, _, volts) in DRIVES {
        if stimuli.insert(topology.hole_net[post], volts).is_some() {
            return Err("shorted stimulus posts".into());
        }
    }
    let mut fixture = Fixture {
        nodes: Default::default(),
        drives: [None; 8],
    };
    let mut holes: [String; 8] = Default::default();
    let mut distinct = BTreeSet::new();
    let part = doc.design().parts.get(&130).ok_or("load OPA2-DIP8 first")?;
    for (&terminal, t) in &part.terminals {
        let i = t
            .pad
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=8).contains(n))
            .ok_or("invalid DIP pad")?
            - 1;
        let pin = Pin {
            instance: 1,
            terminal,
        };
        let hole = topology.pin_hole.get(&pin).ok_or("unseated DIP lead")?;
        let net = topology.hole_net[hole];
        if !distinct.insert(net) {
            return Err(format!("shorted physical pin {}", t.pad));
        }
        fixture.nodes[i] = t.model_pin.clone().ok_or("missing Sim.Pins mapping")?;
        fixture.drives[i] = stimuli.get(&net).copied();
        holes[i] = hole.clone();
    }
    let mut expected = [
        None,
        Some(10e-6),
        Some(30e-6),
        Some(-5.),
        Some(10e-6),
        Some(20e-6),
        None,
        Some(5.),
    ];
    let swapped = fixture.drives[1] == Some(30e-6);
    if swapped {
        expected.swap(1, 2);
    }
    if fixture.drives != expected {
        return Err("unloaded fixture requires all six drives and separate output probes".into());
    }
    let independent = opamp::method(SOURCE, if swapped { b"true" } else { b"false" })?;
    let reference: [f64; 2] = serde_json::from_slice(&independent).map_err(|e| e.to_string())?;

    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::this_program(scratch.path()).map_err(|e| e.to_string())?;
    let limits = Limits::IMPORTER;
    let lease = Budget::new(limits.memory, limits.cores)
        .reserve(&limits)
        .map_err(|e| e.to_string())?;
    let request = Request {
        name: "opa2-dc-reference".into(),
        job: Job::Method {
            name: METHOD.into(),
            input: 0,
            parameters: serde_json::to_vec(&fixture).map_err(|e| e.to_string())?,
        },
        inputs: vec![Input::Sealed(
            SealedBlob::from_bytes("opa2-rev2", SOURCE).map_err(|e| e.to_string())?,
        )],
        limits,
        readable: Vec::new(),
        requirement: Requirement::Confined,
    };
    let report = launcher.run(
        request,
        lease,
        &Cancel::new().map_err(|e| e.to_string())?,
        &mut Discard,
    );
    let Outcome::Completed(JobResult::Method { answer, .. }) = &report.outcome else {
        return Err(report.outcome.words());
    };
    let values: [f64; 2] = serde_json::from_slice(answer).map_err(|e| e.to_string())?;
    let delta = (values[0] - reference[0])
        .abs()
        .max((values[1] - reference[1]).abs());
    let title = if delta > 1e-9 {
        "Solver discrepancy"
    } else if swapped {
        "Terminal discrepancy · pins 2 and 3 reversed"
    } else {
        "Electrical reference matches"
    };
    Ok((
        title.into(),
        format!(
            "OPA2-DIP8 rev 2 · confined SPICE E-source subset, native MNA · pin 1 {} {:.9} V (expected 2 V) · pin 7 {} {:.9} V (expected −1 V) · independent unloaded DC {:.9} / {:.9} V · max Δ {delta:.3e} V (limit 1e−9 V)",
            holes[0], values[0], holes[6], values[1], reference[0], reference[1]
        ),
    ))
}
