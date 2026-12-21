//! Purchased input module and two synthetic, synchronous recordings.
//! Supply no waveform, reference output, timing profile or saved study.
mod process;

use super::*;
use lince_scene::{
    doc::{Definition, DefinitionKind, Direction, DocOp, Interface, Placement, Port},
    ids::{ObjectId, PortId, RevisionId, SlotId},
    model::Text,
};

const WRAP: &str = "module correct_pixel(input wire [7:0] pixel, bias,
                     output wire [7:0] result);
  assign result = pixel + bias;
endmodule
";

pub(in crate::driver) fn place(home: &Path) -> Result<PathBuf, String> {
    archive(home, false)
}

pub(in crate::driver) fn with_process(home: &Path) -> Result<PathBuf, String> {
    archive(home, true)
}

fn archive(home: &Path, with_process: bool) -> Result<PathBuf, String> {
    let dir = home.join("synthetic-pixels");
    std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join("Pixels.ailuros");
    let (mut s, _) = Session::new_project("Pixels", Seed::Sheet).map_err(|e| e.to_string())?;
    let key = RevisionId::generate();
    let slot = SlotId::generate();
    let ports = [
        ("sample", Direction::Input),
        ("offset", Direction::Input),
        ("corrected", Direction::Output),
    ]
    .into_iter()
    .map(|(pin, direction)| {
        Port::directed(PortId::generate(), Text::from(pin), direction, Text::from("integer"))
    })
    .collect();
    let definition = Definition {
        part: ObjectId::generate(),
        name: Text::from("Purchased pixel module"),
        kind: DefinitionKind::Device { interface: Interface { revision: 1, ports } },
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: Default::default(),
    };
    apply(&mut s, Edit::Scene(vec![
        DocOp::Define { key, definition },
        DocOp::Place { slot, placement: Placement::new(key, Pose::IDENTITY) },
        DocOp::Key { slot, from: None, to: Some(Text::from("camera")) },
    ]))?;
    apply(&mut s, Edit::Service {
        slot,
        at: 100,
        action: Action::Fit("PX-03".into()),
    })?;
    let pose = units::calibrate(s.scene(), slot, Pose::IDENTITY).map_err(|e| e.to_string())?;
    apply(&mut s, Edit::Scene(pose))?;
    apply(&mut s, Edit::Source {
        path: "logic/wrap.sv".into(),
        bytes: WRAP.as_bytes().to_vec(),
    })?;

    if with_process {
        process::install(&mut s)?;
    }
    let mut p = desk(&s)?;
    p.id = "input".into();
    p.sensor = "PX-03".into();
    p.workload = "tile 8x5".into();
    p.rule.quantity = "packed input".into();
    p.rule.unit = "pair8".into();
    p.rule.limit = Limit::AtMost(65535.);
    freeze(&mut s, &p)?;
    let mut run = Run {
        id: "pixels".into(),
        plan: plan(&s, &p.id)?.1,
        operator: "Synthetic test only".into(),
        recorded: "Synthetic camera interval".into(),
        actual: "Fixture values, no hardware".into(),
        instrument: "Synthetic recorder".into(),
        duration_ns: 400,
        trace: (0u64..40).map(|i| {
            let word = match i {
                0 => 0x0102,
                1 => 0xfa05,
                2 => 0xfa0a,
                34 => 0xff03,
                _ => i * 256 + 1,
            };
            Sample { ns: i * 10, value: word as f64, error: 0. }
        }).collect(),
    };
    record(&mut s, &run)?;
    p.id = "power".into();
    p.rule.quantity = "whole module".into();
    p.rule.unit = "W".into();
    p.rule.limit = Limit::AtMost(5.);
    freeze(&mut s, &p)?;
    run.id = "consumption".into();
    run.plan = plan(&s, &p.id)?.1;
    run.trace = vec![
        Sample { ns: 0, value: 1.0, error: 0.125 },
        Sample { ns: 400, value: 3.0, error: 0.125 },
    ];
    record(&mut s, &run)?;
    match s.save_revision(&path, Expectation::absent()).map_err(|e| e.to_string())? {
        SaveOutcome::Saved { .. } => Ok(path),
        _ => Err("Could not retain the synthetic input trace.".into()),
    }
}
