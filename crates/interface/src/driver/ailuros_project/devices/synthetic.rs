//! The disconnected freshness exercise of 03. Keep its CSV as a reference
//! on a placement. It is neither a physical sample nor a device binding.
use super::{Bindings, FRESH_MS, ObjectKey, ObjectRef, Session, Shared, file, id_of};
use lince_ailuros_package::Role;
use lince_av::feed::recording::{self, Rehearsal};

const SCENARIO: &str = "unit,session,sequence,capture_ms,receive_ms,expected\n\
                        A,1,40,1000,1090,accept\n\
                        A,1,40,1000,1095,duplicate\n\
                        A,1,41,1100,1201,stale\n\
                        B,1,42,1200,1204,wrong_unit\n\
                        A,2,1,1300,1301,unbound_session\n";

fn target(session: &Session, object: &ObjectRef) -> Result<(String, String), String> {
    let ObjectKey::Placement(slot) = &object.key else {
        return Err("Select the placement that will receive the synthetic recording.".into());
    };
    let id = id_of(object, slot);
    session.resolve(object).map_err(|e| e.to_string())?;
    if Bindings::read(session.bytes_of(file::PATH))?
        .of(&id)
        .is_some()
        || session
            .scene()
            .placements
            .get(slot)
            .is_some_and(|p| p.installed().is_some())
    {
        return Err("Choose an empty placement for the disconnected rehearsal.".into());
    }
    Ok((format!("bench/replays/{id}/freshness.csv"), id))
}

/// Decide the stored rows on the recording's own clock. A different or
/// damaged file must never fall back to the built-in input after reopening.
fn read(session: &Session, object: &ObjectRef) -> Result<Rehearsal, String> {
    let (path, id) = target(session, object)?;
    let member = session
        .sources()
        .get(&path)
        .ok_or("No synthetic recording attached.")?;
    if member.role != Role::Reference || member.bytes != SCENARIO.as_bytes() {
        return Err(format!(
            "{path} differs from the synthetic freshness exercise."
        ));
    }
    let text = std::str::from_utf8(&member.bytes).map_err(|e| e.to_string())?;
    let bound = recording::Bound {
        placement: id,
        unit: "A".into(),
        session: 1,
        limit_ms: FRESH_MS,
    };
    Ok(recording::rehearse(&path, &recording::parse(text)?, &bound))
}

pub(super) fn attach(session: &mut Session, object: &ObjectRef) -> Result<Rehearsal, String> {
    let (path, _) = target(session, object)?;
    if session.bytes_of(&path).is_none() {
        session
            .stage_source(&path, SCENARIO.as_bytes().to_vec(), Role::Reference)
            .map_err(|e| e.to_string())?;
    }
    read(session, object)
}

/// Only presentation uses this route. All live operations continue to
/// require the installed unit and a separate local grant.
pub(super) fn selected(shared: &Shared) -> Option<Rehearsal> {
    let object = shared.selected()?;
    let ObjectKey::Placement(slot) = &object.key else {
        return None;
    };
    let s = shared.session.borrow();
    let path = format!("bench/replays/{}/freshness.csv", id_of(&object, slot));
    s.bytes_of(&path)?;
    read(&s, &object).ok()
}

pub(super) fn summary(r: &Rehearsal) -> String {
    format!(
        "Synthetic recording · {} of {} accepted · {} live consumer(s) reached · {} device action(s) · {} Karma grant(s) used",
        r.accepted(),
        r.decisions.len(),
        r.consumers_reached,
        r.device_actions,
        r.karma_grants
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::{Limits, read::Archive};
    use lince_ailuros_project::session::{Expectation, SaveOutcome, Seed};

    #[test]
    fn the_saved_rehearsal_is_specific_to_one_empty_placement_and_carries_no_access() {
        let (mut s, _) = Session::new_project("Fixture", Seed::Sheet).unwrap();
        let placed = super::super::tests::place(&mut s, 2);
        let rehearsal = attach(&mut s, &placed[0]).unwrap();
        assert_eq!(rehearsal.accepted(), 1);
        assert_eq!(rehearsal.latest().unwrap().age_ms(), Some(90));
        assert_eq!(
            rehearsal
                .decisions
                .iter()
                .map(|r| r.verdict.word())
                .collect::<Vec<_>>(),
            [
                "accept",
                "duplicate",
                "stale",
                "wrong_unit",
                "unbound_session"
            ]
        );
        assert_eq!(
            (
                rehearsal.consumers_reached,
                rehearsal.device_actions,
                rehearsal.karma_grants
            ),
            (0, 0, 0)
        );
        assert!(read(&s, &placed[1]).is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Fixture.ailuros");
        let saved = s.save_revision(&path, Expectation::absent()).unwrap();
        assert!(matches!(saved, SaveOutcome::Saved { .. }));
        drop(s);
        let mut archive = Archive::open_path(&path).unwrap();
        let (mut opened, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        assert_eq!(read(&opened, &placed[0]).unwrap(), rehearsal);
        assert!(opened.bytes_of(file::PATH).is_none());
        super::super::tests::install(&mut opened, &placed[0], "B", 10);
        assert!(read(&opened, &placed[0]).is_err());
        assert!(attach(&mut opened, &placed[0]).is_err());
    }
}
