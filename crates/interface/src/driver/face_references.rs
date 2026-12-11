//! The Laboratory's face references bench (Workspace stage 060): solid-face references kept
//! through a rebuild by the CAD history's per-operation face maps (`lince_world::cad_history`),
//! on stage 059's bounded bracket (`lince_laboratory::bracket`).
//!
//! The bracket adapter emits the correspondence of its generated surfaces.
//! This view follows those identities. The dimensioned solid editor offers
//! the confined-worker rebuild separately after explicit approval.

use lince_laboratory::bracket::history::{BRACKET, Build, Patch, features, source_key};
use lince_world::cad_history::{Cache, Error, Match, trace};
use std::sync::Arc;

pub const BENCH: &str = "Face references";

/// The largest distance of the bore's facet corners from the bore's radius, mm.
fn bore_error(build: &Build) -> f64 {
    let solid = &build.solid;
    let radius = solid.sketch.bore / 2.;
    solid.triangles[build.faces[&Patch::Bore].facets.clone()]
        .iter()
        .flatten()
        .map(|&v| {
            let [x, y, _] = solid.xyz[v as usize];
            ((x * x + y * y).sqrt() - radius).abs()
        })
        .fold(0., f64::max)
}

fn said(build: &Build, m: &Match) -> String {
    match m {
        Match::Exact(face) => format!("the same {} face (exact)", build.name(*face)),
        Match::Split(faces) => format!(
            "split into {} (ambiguous)",
            faces
                .iter()
                .map(|&f| build.name(f))
                .collect::<Vec<_>>()
                .join(" and ")
        ),
        Match::Removed => "removed".to_string(),
        Match::Unknown => "unknown to the operation's map".to_string(),
    }
}

/// "Face references": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    let mut out = Vec::new();
    let mut ok = true;
    let generated = (|| -> Result<_, String> {
        let start = Build::first(BRACKET)?;
        let resized = start.apply(b"width=100")?;
        let shelled = resized.apply(b"shell=2")?;
        let removed = shelled.apply(b"shell=0")?;
        Ok((start, resized, shelled, removed))
    })();
    let Ok((start, resized, shelled, removed)) = generated else {
        return ("Face references · bracket generation failed".into(), out);
    };
    let resize = std::slice::from_ref(&resized.history.map);
    let bore = trace(start.id(Patch::Bore), resize);
    ok &= bore == Match::Exact(resized.id(Patch::Bore)) && bore_error(&resized) < 1e-9;
    out.push(format!(
        "Selected the bore face · resized the bracket 80 → 100 mm · after the rebuild: {} · its facets {:.6} mm from the 5 mm radius",
        said(&resized,&bore),
        bore_error(&resized)
    ));

    // A reference to the top, split by the pocket shell, repaired before use.
    let ops = [resized.history.map.clone(), shelled.history.map.clone()];
    let top = trace(start.id(Patch::Top), &ops);
    ok &= matches!(top, Match::Split(_));
    out.push(format!(
        "Selected the top face · resized, then a 2 mm pocket shell · after the rebuild: {}",
        said(&shelled, &top)
    ));
    let usable = |m: &Match| matches!(m, Match::Exact(_));
    out.push(format!(
        "Using the top face: {}",
        if usable(&top) {
            "accepted".to_string()
        } else {
            "refused, the reference is ambiguous; repair it first".to_string()
        }
    ));
    ok &= !usable(&top);
    let wrong = top.repair(shelled.id(Patch::Wall));
    ok &= wrong.is_none();
    out.push(format!(
        "Repair with the wall: {}",
        match wrong {
            Some(f) => format!("accepted as {}", shelled.name(f)),
            None => "refused, not a candidate of the split".to_string(),
        }
    ));
    let repaired = top.repair(shelled.id(Patch::Top));
    ok &= repaired == Some(shelled.id(Patch::Top));
    out.push(format!(
        "Repair with the top: {}",
        match repaired {
            Some(f) => format!("the {} rim, used by the next feature", shelled.name(f)),
            None => "refused".to_string(),
        }
    ));
    let gone = trace(
        shelled.id(Patch::Ledge),
        std::slice::from_ref(&removed.history.map),
    );
    out.push(format!(
        "The pocket's ledge after the shell is taken away: {}",
        said(&removed, &gone)
    ));

    // A ten-feature history through the cache: the last feature edited is evaluated alone.
    let mut features = features();
    let mut cache = Cache::new(4 << 20, 3);
    let base = Arc::new(start.product());
    let source = source_key(BRACKET);
    let apply = |build: &Build, op: &[u8]| build.apply(op).map(Build::product);
    let full = cache.rebuild(source, base.clone(), &features, || false, apply);
    let Some(last) = features.last_mut() else {
        return ("Face references: no history".into(), out);
    };
    *last = b"bore=16".to_vec();
    let edited = cache.rebuild(source, base.clone(), &features, || false, apply);
    match (&full, &edited) {
        (Ok((_, first)), Ok((product, again))) => {
            ok &= *first == 10 && *again == 1 && product.shape.solid.sketch.bore == 16.;
            out.push(format!(
                "Ten-feature history: the first rebuild evaluated {first} features; with the last feature edited (bore 14 → 16 mm), {again} · cache {} bytes",
                cache.bytes()
            ));
        }
        _ => {
            ok = false;
            out.push("Ten-feature history: a rebuild failed".to_string());
        }
    }
    out.push(format!("In-process bracket adapter · checkpoint spacing {} · {} retained · approve a confined run in Dimensioned solid for worker counts",cache.stride(),cache.checkpoints()));
    let before = (cache.bytes(), cache.checkpoints());
    let mut checks = 0;
    let cancelled = cache.rebuild(
        *blake3::hash(b"another history").as_bytes(),
        base,
        &features,
        || {
            checks += 1;
            checks > 18
        },
        apply,
    );
    let refused = matches!(cancelled, Err(Error::Cancelled))
        && before == (cache.bytes(), cache.checkpoints());
    ok &= refused;
    out.push(format!(
        "A rebuild cancelled part way: {}",
        if refused {
            "no product kept"
        } else {
            "not refused"
        }
    ));

    let status = if ok {
        "Face references: the bore found again after a resize; the split top named ambiguous, a wrong repair refused and repaired with the rim; the last of ten features evaluated alone".to_string()
    } else {
        "Face references: outside its checks (see the lines)".to_string()
    };
    (status, out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_bench_passes_its_checks() {
        let (status, lines) = super::bench();
        assert!(
            status.starts_with("Face references: the bore found again"),
            "{status}\n{}",
            lines.join("\n")
        );
    }
}
