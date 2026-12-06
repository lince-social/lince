//! The Laboratory's joint loads bench (Workspace stage 179): net elbow and shoulder moments of a
//! measured arm motion by planar inverse dynamics (`lince_dynamics::inverse_dynamics`), checked
//! against the closed-form Lagrangian of the same two-link model.
//!
//! The segment lengths come from stage 038's fixture rig (Shoulder to Elbow, Elbow to Wrist). The
//! structures each joint moves come from stage 040's anatomical reference pack. The segment masses
//! and inertias come from an anthropometric table, held as a stage-142 chain. The measured markers
//! and hand force are synthetic, generated in code with stated noise. The bench also shows the
//! noise replicas' spread, the parameter sensitivity, the underdetermined quantities, the refusal
//! of a moving shoulder, a cancelled replica run and a replay.

use lince_dynamics::inverse_dynamics::{
    self, JointMap, METHOD, Quota, SEGMENT_SOURCE, Settings, Stop,
};
use lince_world::anatomy::{self, Reference};
use lince_world::skin::fixture;
use std::cell::Cell;

/// The panel's button that runs the bench.
pub const BENCH: &str = "Joint loads";

const SAMPLES: usize = 401;
const SEED: u64 = 179;
const REPLICAS: usize = 16;

/// The fixture rig's two segment lengths (m) and the joint map from the anatomical reference.
fn subject() -> Result<(f64, f64, JointMap), String> {
    let rig = fixture::rig();
    let rest = rig.rest_world();
    let at = |name: &str| -> Result<[f64; 3], String> {
        let i = rig
            .joints
            .iter()
            .position(|j| j.name == name)
            .ok_or_else(|| format!("the fixture rig has no {name}"))?;
        let t = rest[i].translation;
        Ok([t.x, t.y, t.z].map(f64::from))
    };
    let distance = |a: [f64; 3], b: [f64; 3]| {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    let (shoulder, elbow, wrist) = (at("Shoulder")?, at("Elbow")?, at("Wrist")?);
    let pack = Reference::open(&anatomy::pack_text()).map_err(|e| format!("{e:?}"))?;
    let moved = |joint: &str| -> Vec<String> {
        pack.moved_by(joint).iter().map(|s| s.id.clone()).collect()
    };
    let map = JointMap {
        joints: ["Shoulder".to_string(), "Elbow".to_string()],
        segments: ["upper-arm".to_string(), "forearm".to_string()],
        structures: [moved("Shoulder"), moved("Elbow")],
        anatomy: format!("{} {}", pack.header.id, pack.header.version),
    };
    Ok((distance(shoulder, elbow), distance(elbow, wrist), map))
}

fn lines() -> Result<(String, Vec<String>), String> {
    let fail = |e: inverse_dynamics::Refusal| e.to_string();
    let (upper, forearm, map) = subject()?;
    let (_, motion, load, noise) = inverse_dynamics::bench_case();
    let chain = inverse_dynamics::arm(70., upper, forearm);
    let m = inverse_dynamics::synthetic(&chain, &motion, &load, noise, 100., SAMPLES, SEED, 0.);
    let e = inverse_dynamics::estimate(&chain, &m, Settings::default(), &map, Quota::default())
        .map_err(fail)?;
    let c = inverse_dynamics::compare(&chain, &motion, &load, &e);
    let (u, _) = inverse_dynamics::uncertainty(
        &chain,
        &motion,
        &load,
        noise,
        SAMPLES,
        REPLICAS,
        SEED,
        Quota::default(),
        || false,
    )
    .map_err(fail)?;
    let (a, b) = (&chain.links[0], &chain.links[1]);

    let mut out = vec![
        format!(
            "Method {}/{} · reference: closed-form Lagrangian of the same two-link model",
            METHOD.id, METHOD.version
        ),
        format!(
            "Segments · upper arm {:.3} kg, forearm and hand {:.3} kg · lengths {:.3} m and {:.3} m from the fixture rig",
            a.mass, b.mass, a.length, b.length
        ),
        format!(
            "Map · {} moves {} · {} moves {} · {}",
            map.joints[0],
            map.structures[0].join(" "),
            map.joints[1],
            map.structures[1].join(" "),
            map.anatomy
        ),
        format!(
            "Measured · {} · {} samples, {} left out at each end",
            e.sources[0], SAMPLES, e.excluded
        ),
        format!(
            "Shoulder · RMS {:.3} N·m, largest {:.3} N·m off (bounds 0.25 and 1) · peak {:.2} N·m",
            c.rms[0], c.max[0], c.peak
        ),
        format!(
            "Elbow · RMS {:.3} N·m, largest {:.3} N·m off (bounds 0.25 and 1)",
            c.rms[1], c.max[1]
        ),
        format!(
            "Noise replicas · {} · σ {:.3} N·m shoulder, {:.3} N·m elbow · their mean within {:.3} N·m",
            u.replicas,
            u.sigma[0],
            u.sigma[1],
            u.mean_error[0].max(u.mean_error[1])
        ),
        format!(
            "Segment parameters +10 % · the moments shift up to {:.3} and {:.3} N·m (the result is conditional on them)",
            u.parameters[0], u.parameters[1]
        ),
        format!("Underdetermined · {}", e.underdetermined.join(" · ")),
    ];

    let mut unloaded = m.clone();
    unloaded.force = None;
    let blind = inverse_dynamics::estimate(
        &chain,
        &unloaded,
        Settings::default(),
        &map,
        Quota::default(),
    )
    .map_err(fail)?;
    let flagged = blind
        .underdetermined
        .iter()
        .any(|u| u.starts_with("the hand load"));
    out.push(format!(
        "No force channel · the hand load {} · the elbow is up to {:.2} N·m off the loaded reference",
        if flagged {
            "is reported underdetermined"
        } else {
            "is not reported"
        },
        inverse_dynamics::compare(&chain, &motion, &load, &blind).max[1]
    ));
    let swaying =
        inverse_dynamics::synthetic(&chain, &motion, &load, noise, 100., SAMPLES, SEED, 0.02);
    out.push(
        match inverse_dynamics::estimate(
            &chain,
            &swaying,
            Settings::default(),
            &map,
            Quota::default(),
        ) {
            Err(why) => format!("Shoulder sway 20 mm · refused: {why}"),
            Ok(_) => "Shoulder sway 20 mm · accepted".to_string(),
        },
    );
    let asked = Cell::new(0_u32);
    let (partial, stop) = inverse_dynamics::uncertainty(
        &chain,
        &motion,
        &load,
        noise,
        SAMPLES,
        REPLICAS,
        SEED,
        Quota::default(),
        || {
            asked.set(asked.get().saturating_add(1));
            asked.get() > 3
        },
    )
    .map_err(fail)?;
    out.push(match stop {
        Some(Stop::Cancelled { replicas }) => format!(
            "Cancelled · after {replicas} replicas · their spread kept (σ {:.3} N·m shoulder)",
            partial.sigma[0]
        ),
        None => "Cancelled · the replicas were not stopped".to_string(),
    });
    let again = inverse_dynamics::synthetic(&chain, &motion, &load, noise, 100., SAMPLES, SEED, 0.);
    let replayed =
        inverse_dynamics::estimate(&chain, &again, Settings::default(), &map, Quota::default())
            .map_err(fail)?
            == e;
    out.push(if replayed {
        "Replay · the same estimate".to_string()
    } else {
        "Replay · the estimate differs".to_string()
    });
    out.push(format!("Segment source · {SEGMENT_SOURCE}"));
    out.push(format!("Unsupported · {}", METHOD.unsupported.join(" · ")));
    out.push(format!("Error bounds · {}", METHOD.error));
    out.push(format!("Resources · {}", METHOD.resources));

    let status = format!(
        "{BENCH}: shoulder and elbow moments {} the reference (RMS {:.3} and {:.3} N·m); σ {:.3} N·m over {} replicas; {}",
        if c.within() { "within" } else { "outside" },
        c.rms[0],
        c.rms[1],
        u.sigma[0].max(u.sigma[1]),
        u.replicas,
        if replayed {
            "replayed"
        } else {
            "replay differs"
        }
    );
    Ok((status, out))
}

/// "Joint loads": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    match lines() {
        Ok(shown) => shown,
        Err(why) => (format!("{BENCH}: {why}"), Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bench_estimates_within_the_reference() {
        let (status, lines) = bench();
        assert!(
            status
                .starts_with("Joint loads: shoulder and elbow moments within the reference (RMS "),
            "{status}"
        );
        assert!(status.ends_with(" over 16 replicas; replayed"), "{status}");
        let begins = |prefix: &str| lines.iter().any(|l| l.starts_with(prefix));
        assert!(begins("Method planar-arm-newton-euler/1 · "));
        assert!(begins(
            "Segments · upper arm 1.960 kg, forearm and hand 1.540 kg · lengths 0.300 m and 0.250 m"
        ));
        assert!(begins("Map · Shoulder moves S01 S02 S03 · Elbow moves "));
        assert!(begins(
            "Measured · synthetic: 100 Hz, 1.0 mm marker and 0.20 N force noise, seed 179 · 401 samples, 15 left out at each end"
        ));
        assert!(begins("Shoulder · RMS "));
        assert!(begins("Elbow · RMS "));
        assert!(begins("Noise replicas · 16 · "));
        assert!(begins("Segment parameters +10 % · "));
        assert!(begins("Underdetermined · how each net moment splits"));
        assert!(begins(
            "No force channel · the hand load is reported underdetermined · "
        ));
        assert!(begins("Shoulder sway 20 mm · refused: "));
        assert!(begins("Cancelled · after 3 replicas · "));
        assert!(lines.contains(&"Replay · the same estimate".to_string()));
    }
}
