//! The Laboratory's frame inspection (Workspace stage 095: Vision tasks VSN.T01, DCV.6, DCV.8), on
//! `lince_av::feed::vision`.
//!
//! The fixture's doorway camera (stage 094's ESP wire, fed by a synthetic device over an
//! in-memory connection) is inspected by Fiote and by the native control through the same
//! permitted, expiring frame reference: Fiote is a scripted Actor (no model provider is called)
//! that picks the operator from the offer; the operator reads the decoded picture on the CPU and
//! says whether the light is on and where the moving object is. The visible input changes twice
//! (the light comes on, then dims, and the object moves), and each observation is compared with
//! the fixture's own answer. Then the visitor's access is revoked between the ask and the run:
//! the run is refused and the referenced frame released; an over-budget inspection holds nothing.

pub(crate) mod live;

use lince_av::feed::Access;
use lince_av::feed::RefRefused;
use lince_av::feed::Viewer;
use lince_av::feed::decode::SQUARE;
use lince_av::feed::fixture::{self, DOORWAY, FULL_HD, TABLE};
use lince_av::feed::ingress::room_frame;
use lince_av::feed::vision::{
    Ask, Budget, Choice, Inspector, Light, LightAndObject, Observation, Refusal, Scripted,
};

/// The panel's button.
pub const TITLE: &str = "Inspect a frame";
pub const WORKING: &str = "Inspect a frame: asking Fiote about the doorway camera…";
pub const NO_THREAD: &str = "Inspect a frame: no thread could be started for the run";

const T0: u64 = 10_000_000_000;
const SECOND: u64 = 1_000_000_000;
const OWNER: Viewer = Viewer(1);
const VISITOR: Viewer = Viewer(2);
const QUESTION: &str = "Is the light on, and where is the object?";

/// Fiote's script: the offered operator that reads images and needs no calibration.
fn fiote(ask: &Ask) -> Result<Choice, String> {
    ask.operators
        .iter()
        .find(|o| o.modality == "luma image" && !o.needs_calibration)
        .map(|o| Choice {
            operator: o.name.clone(),
            reason: "an image-space operator answers without calibration".into(),
        })
        .ok_or_else(|| "no operator reads images".to_string())
}

/// Whether an observation agrees with the fixture's own answer for its frame.
fn agrees(o: &Observation) -> bool {
    let truth = room_frame(o.size, o.sequence);
    let half = f64::from(SQUARE) / 2.0 - 0.5;
    let step = [f64::from(o.size[0]) / 64.0, f64::from(o.size[1]) / 48.0];
    o.light == Light::of_level(f64::from(truth.light))
        && o.object.is_some_and(|c| {
            (c[0] - f64::from(truth.square[0]) - half).abs() <= step[0]
                && (c[1] - f64::from(truth.square[1]) - half).abs() <= step[1]
        })
}

fn said(o: &Observation) -> String {
    let truth = room_frame(o.size, o.sequence);
    let object = o.object.map_or("no object".to_string(), |c| {
        format!("object at ({:.0}, {:.0})", c[0], c[1])
    });
    format!(
        "Frame {} · {} · light {} · {object} · fixture: light {}, object at ({}, {}) · {}",
        o.sequence,
        match o.by {
            lince_av::feed::vision::By::Fiote => "Fiote",
            lince_av::feed::vision::By::Native => "native control",
        },
        o.light.word(),
        Light::of_level(f64::from(truth.light)).word(),
        truth.square[0] + SQUARE / 2,
        truth.square[1] + SQUARE / 2,
        if agrees(o) { "agrees" } else { "disagrees" }
    )
}

/// "Inspect a frame": the status line and the lines under it.
pub fn showcase() -> (String, Vec<String>) {
    match run() {
        Ok(out) => out,
        Err(why) => (format!("{TITLE}: {why}"), Vec::new()),
    }
}

fn run() -> Result<(String, Vec<String>), String> {
    let (mut feeds, link, _room) = fixture::feeds().ok_or("the fixture's cameras were refused")?;
    let mut out = Vec::new();
    let mut outside: Vec<&str> = Vec::new();
    let text = |r: Refusal| r.to_string();
    feeds
        .grant(DOORWAY, OWNER, Access::Pixels)
        .map_err(|e| e.to_string())?;
    feeds
        .grant(DOORWAY, VISITOR, Access::Pixels)
        .map_err(|e| e.to_string())?;
    // The visitor can inspect doorway pixels, but sees the second feed's metadata only.
    feeds
        .grant(TABLE, OWNER, Access::Pixels)
        .map_err(|e| e.to_string())?;
    feeds
        .grant(TABLE, VISITOR, Access::Metadata)
        .map_err(|e| e.to_string())?;
    let mut ins = Inspector::new(
        vec![Box::new(LightAndObject::default())],
        Budget { per_second: 2 },
    );

    // Fiote, then the native control, as the visible input changes.
    let mut seen = Vec::new();
    for (k, seq) in [1u64, 31, 61].into_iter().enumerate() {
        let now = T0 + (k as u64) * SECOND;
        fixture::send_doorway(&link, FULL_HD, seq, seq);
        feeds.pump(now);
        let asked = match k {
            1 => {
                let table = feeds.view(TABLE, VISITOR, now).map_err(|e| e.to_string())?;
                let denied = ins.native(&mut feeds, TABLE, VISITOR, LightAndObject::NAME, now);
                if table.pixels.is_some()
                    || table.frame.as_ref().map(|(m, _)| m.source) != Some(TABLE)
                    || !matches!(denied, Err(Refusal::Reference(RefRefused::Denied)))
                    || feeds.refs_held(TABLE) != 0
                {
                    return Err("The second feed did not enforce metadata-only access.".into());
                }
                ins.native(&mut feeds, DOORWAY, VISITOR, LightAndObject::NAME, now)
            }
            _ => ins.ask(
                &mut feeds,
                DOORWAY,
                OWNER,
                &mut Scripted(fiote),
                QUESTION,
                false,
                now,
            ),
        };
        let pending = asked.map_err(text)?;
        let viewer = pending.reference.viewer;
        let meta = pending.reference.meta.clone();
        let o = ins.run(&mut feeds, pending, now).map_err(text)?;
        if viewer != (if k == 1 { VISITOR } else { OWNER })
            || meta.source != DOORWAY
            || o.source != meta.source
            || o.generation != meta.generation
            || o.capture_ns != meta.capture_ns
            || o.sequence != seq
            || o.sequence != meta.sequence
            || o.size != FULL_HD
            || feeds.refs_held(DOORWAY) != 0
        {
            return Err("The observation did not match its issued frame or release it.".into());
        }
        if viewer == VISITOR {
            out.push(format!(
                "Visitor · source {} frame {} generation {} · source {} metadata only",
                o.source.0, o.sequence, o.generation, TABLE.0
            ));
        }
        if !agrees(&o) {
            outside.push("an observation");
        }
        out.push(said(&o));
        seen.push(o);
    }
    let lights: Vec<&str> = seen.iter().map(|o| o.light.word()).collect();
    if lights != ["off", "on", "dim"] {
        outside.push("the light sequence");
    }

    // The visitor's access revoked between the ask and the run.
    let now = T0 + 3 * SECOND;
    fixture::send_doorway(&link, FULL_HD, 62, 62);
    feeds.pump(now);
    let pending = ins
        .ask(
            &mut feeds,
            DOORWAY,
            VISITOR,
            &mut Scripted(fiote),
            QUESTION,
            false,
            now,
        )
        .map_err(text)?;
    fixture::send_doorway(&link, FULL_HD, 63, 63);
    feeds.pump(now + SECOND / 30);
    let held = feeds.pool().held();
    feeds.revoke(DOORWAY, VISITOR).map_err(|e| e.to_string())?;
    let released = feeds.pool().held();
    let runs = ins.runs;
    let refused = ins.run(&mut feeds, pending, now + SECOND / 30);
    let again = ins.native(
        &mut feeds,
        DOORWAY,
        VISITOR,
        LightAndObject::NAME,
        now + SECOND / 30,
    );
    if refused != Err(Refusal::Reference(RefRefused::Revoked))
        || !matches!(again, Err(Refusal::Reference(RefRefused::Denied)))
        || feeds.refs_held(DOORWAY) != 0
        || !feeds.acquiring(DOORWAY)
        || !feeds.acquiring(TABLE)
        || released >= held
        || ins.runs != runs
    {
        outside.push("the revocation");
    }
    out.push(format!(
        "Revoked the visitor before inference · {} · surfaces held {held} → {released} · nothing \
         inferred",
        refused
            .err()
            .map_or("answered".to_string(), |r| r.to_string())
    ));

    // The owner, still permitted, is answered; a second inspection right after is over the
    // budget and refused before any frame is held.
    let answered = now + SECOND / 30;
    let pending = ins
        .native(&mut feeds, DOORWAY, OWNER, LightAndObject::NAME, answered)
        .map_err(text)?;
    ins.run(&mut feeds, pending, answered).map_err(text)?;
    let over = ins.native(
        &mut feeds,
        DOORWAY,
        OWNER,
        LightAndObject::NAME,
        now + SECOND / 10,
    );
    let budget_held = feeds.refs_held(DOORWAY);
    if !matches!(over, Err(Refusal::Budget { .. })) || budget_held != 0 {
        outside.push("the budget");
    }
    out.push(format!(
        "The owner answered, then a second inspection at once · {} · frame references held \
         {budget_held}",
        over.err().map_or("answered".to_string(), |r| r.to_string())
    ));

    // Both sources still have an owner until the last request has been checked.
    feeds.revoke(TABLE, VISITOR).map_err(|e| e.to_string())?;
    for source in [DOORWAY, TABLE] {
        feeds.revoke(source, OWNER).map_err(|e| e.to_string())?;
        if feeds.acquiring(source) || feeds.refs_held(source) != 0 {
            return Err("A feed still holds a reader or reference after release.".into());
        }
    }
    let held = feeds.pool().held();
    if held != 0 {
        return Err(format!("{held} decoded surfaces remain after release."));
    }
    out.push(format!(
        "Both feeds released · 0 frame references · {held} decoded surfaces"
    ));

    let status = if outside.is_empty() {
        format!(
            "{TITLE}: Fiote and the native control saw the light go off, on and dim and the object \
             move, as the fixture says; a revoked request was refused and its frame released"
        )
    } else {
        format!("{TITLE}: outside the expectation at {}", outside.join(", "))
    };
    Ok((status, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_inspection_agrees_with_the_fixture_and_refuses_after_revocation() {
        let (status, lines) = showcase();
        assert_eq!(
            status,
            "Inspect a frame: Fiote and the native control saw the light go off, on and dim and \
             the object move, as the fixture says; a revoked request was refused and its frame \
             released",
            "{lines:#?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Frame 1 · Fiote · light off"))
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Frame 31 · native control · light on"))
        );
        assert!(lines.iter().any(|line| {
            line == "Visitor · source 94001 frame 31 generation 1 · source 94002 metadata only"
        }));
        assert!(lines.iter().any(|line| {
            line == "Both feeds released · 0 frame references · 0 decoded surfaces"
        }));
        assert!(lines.iter().any(|l| l.starts_with(
            "Revoked the visitor before inference · access was revoked before the frame was used"
        )));
    }
}
