//! Input for the driver's synthetic-campaign directive. Only the recording
//! and its fixed conditions are supplied. The installed app must derive all
//! decisions, service schedules and energy totals from the saved package.
use super::{acceptance, placements};
use lince_ailuros_project::{
    acceptance::{Limit, campaign::*},
    service::Action,
    session::{Edit, Expectation, SaveOutcome, Seed, Session},
    units,
};
use lince_scene::doc::Pose;
use std::path::{Path, PathBuf};

pub(in crate::driver) mod pixels;

fn desk(s: &Session) -> Result<Plan, String> {
    Ok(Plan {
        id: "registration".into(),
        mode: Mode::Desk,
        repeat: None,
        safety: None,
        build: acceptance::build(s, "synthetic".into())?,
        course: "three targets".into(),
        workload: "grid A".into(),
        surface: "oak".into(),
        calibration_surface: "glass".into(),
        held_out: "steel".into(),
        sensor: "DU-01".into(),
        calibration: "Synthetic calibration".into(),
        procedure: "Synthetic desk replay".into(),
        rule: Rule {
            quantity: "offset".into(),
            unit: "mm".into(),
            limit: Limit::AtMost(2.0),
            method: "Bounded fixture input".into(),
            measure: Measure::Peak,
            basis: Basis::Hard,
        },
        prediction: None,
        predecessor: None,
    })
}

fn apply(session: &mut Session, edit: Edit) -> Result<(), String> {
    let change = session.preview(&edit).map_err(|e| e.to_string())?;
    session.apply(change).map_err(|e| e.to_string())?;
    Ok(())
}

fn sample(s: &mut Session, id: &str, plan: &str, value: f64, error: f64) -> Result<(), String> {
    let (_, link) = lince_ailuros_project::acceptance::campaign::plan(s, plan)?;
    let power = plan == "power";
    record(
        s,
        &Run {
            id: id.into(),
            plan: link,
            operator: "Synthetic test only".into(),
            recorded: "Fixture day, noon".into(),
            actual: "Simulated desk, no hardware".into(),
            instrument: "Synthetic trace".into(),
            duration_ns: if power { 3_600_000_000_000 } else { 20 },
            trace: vec![Sample {
                ns: if power { 0 } else { 10 },
                value,
                error,
            }],
        },
    )?;
    Ok(())
}

/// Use the project writer and normal adoption checks. The reader sees
/// the archive alone, with no originating installation or device session.
pub(in crate::driver) fn place(home: &Path) -> Result<PathBuf, String> {
    let dir = home.join("synthetic-campaign");
    std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join("Archive.ailuros");
    let (mut s, opened) =
        Session::new_project("Archive", Seed::Sheet).map_err(|e| e.to_string())?;
    placements::place_in(&mut s, &opened.project, None, "Synthetic pack", 1)?;
    let slot = placements::nth(s.scene(), 1).ok_or("Missing test installation")?;
    // Record the installation and service history together, just like Physical units.
    apply(
        &mut s,
        Edit::Service {
            slot,
            at: 100,
            action: Action::Fit("DU-01".into()),
        },
    )?;
    let pose = units::calibrate(s.scene(), slot, Pose::IDENTITY).map_err(|e| e.to_string())?;
    apply(&mut s, Edit::Scene(pose))?;
    let mut p = desk(&s)?;
    freeze(&mut s, &p)?;
    for (id, value) in [("low", 1.6), ("miss", 2.3), ("straddle", 1.9)] {
        sample(&mut s, id, &p.id, value, 0.2)?;
    }
    p.id = "power".into();
    p.rule.quantity = "input".into();
    p.rule.unit = "W".into();
    p.rule.limit = Limit::AtMost(5.0);
    freeze(&mut s, &p)?;
    sample(&mut s, "noon", &p.id, 4.0, 0.0)?;
    // A second observation independently identifies zero idle demand for the
    // charge-efficiency case. It is never used to erase the noon workload.
    sample(&mut s, "idle", &p.id, 0.0, 0.0)?;
    match s.save_revision(&path, Expectation::absent()).map_err(|e| e.to_string())? {
        SaveOutcome::Saved { .. } => Ok(path),
        _ => Err("The synthetic instrument archive could not be adopted.".into()),
    }
}

/// A legal separator inside an unsupported member catches attempts to recover
/// a package key by splitting the human-readable row. Include the prefix as
/// a distinct member so a wrong selection cannot be mistaken for success.
pub(in crate::driver) fn inventory(home: &Path) -> Result<PathBuf, String> {
    use lince_ailuros_package::Role;

    let dir = home.join("synthetic-inventory");
    std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join("Inventory.ailuros");
    let (mut s, _) = Session::new_project("Inventory", Seed::Sheet).map_err(|e| e.to_string())?;
    for (name, text) in [
        ("assembly/A", "different member"),
        ("assembly/A · note.txt", "retained bytes\n"),
    ] {
        s.stage_source(name, text.as_bytes().to_vec(), Role::Source)
            .map_err(|e| e.to_string())?;
    }
    s.save_revision(&path, Expectation::absent())
        .map_err(|e| e.to_string())?
        .receipt()
        .ok_or("Could not save the inventory sample")?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::{Limits, read::Archive};
    use lince_ailuros_project::{check::Status, service::Phase};

    #[test]
    fn synthetic_campaign_reopens_with_its_commissioned_interval_and_raw_samples() {
        let dir = tempfile::tempdir().unwrap();
        let path = place(dir.path()).unwrap();
        let mut file = Archive::open_path(&path).unwrap();
        let (s, _) = Session::open(&mut file, Limits::DEFAULT).unwrap();
        let slot = s.scene().installed_at("DU-01").unwrap();
        assert_eq!(s.installation_key(slot), Some((100, 0)));
        assert_eq!(s.service_phase(slot).unwrap(), Some(Phase::Commissioned));
        assert_eq!(ids(&s, RUNS).count(), 5);
        for (id, value, error, status) in [
            ("low", 1.6, 0.2, Status::Passed),
            ("miss", 2.3, 0.2, Status::Failed),
            ("straddle", 1.9, 0.2, Status::Inconclusive),
            ("noon", 4.0, 0.0, Status::Passed),
            ("idle", 0.0, 0.0, Status::Passed),
        ] {
            let (run, plan) = observation(&s, id).unwrap();
            assert_eq!(run.operator, "Synthetic test only");
            assert_eq!(run.trace.len(), 1);
            assert_eq!((run.trace[0].value, run.trace[0].error), (value, error));
            assert_eq!(plan.build.fitted(&s, "DU-01").unwrap(), slot.to_string());
            plan.build.current(&s).unwrap();
            assert_eq!(decide(&plan, Some(&run)).status, status);
            assert_eq!(decide(&plan, None).status, Status::Unrun);
        }
    }
}
