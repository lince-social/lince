//! The Laboratory's face references bench (Workspace stage 060): solid-face references kept
//! through a rebuild by the CAD history's per-operation face maps (`lince_world::cad_history`),
//! on stage 059's bounded bracket (`lince_laboratory::bracket`).
//!
//! The bracket's facets carry their face class (outer, base, bore, ledge, wall, top). Each
//! operation's face map comes from the classes before and after it: a class on both sides is the
//! same face, a class that disappears is removed, and the pocket shell cut down from the top
//! splits the old top face into the pocket's ledge and the remaining rim. A reference to the bore
//! is followed through a resize and found again (its facets still at the bore's radius); a
//! reference to the top is split by the shell, named ambiguous, refused when used, refused when
//! repaired with a face outside the split, and repaired with the rim. A ten-feature history is
//! rebuilt through the content-addressed cache: an edit of the last feature evaluates one feature.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use lince_laboratory::bracket::{Sketch, Solid};
use lince_world::cad_history::{Cache, Error, Face, Match, Product, trace};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Face references";

const NAMES: [&str; 6] = ["outer", "base", "bore", "ledge", "wall", "top"];
const BORE: Face = 3;
const LEDGE: Face = 4;
const WALL: Face = 5;
const TOP: Face = 6;

const BRACKET: Sketch = Sketch {
    width: 80.,
    depth: 40.,
    height: 8.,
    bore: 10.,
    fillet: 0.,
    shell: 0.,
    top_scale: 1.,
};

fn name(face: Face) -> &'static str {
    face.checked_sub(1)
        .and_then(|i| NAMES.get(i as usize))
        .copied()
        .unwrap_or("unknown")
}

fn classes(solid: &Solid) -> BTreeSet<Face> {
    solid.face.iter().map(|&c| Face::from(c)).collect()
}

/// The operation's face map from the classes before and after it.
fn face_map(before: &Solid, after: &Solid) -> BTreeMap<Face, BTreeSet<Face>> {
    let (old, new) = (classes(before), classes(after));
    let shelled = before.sketch.shell == 0. && after.sketch.shell > 0.;
    old.iter()
        .map(|&face| {
            let to = if shelled && face == TOP {
                BTreeSet::from([LEDGE, TOP])
            } else if new.contains(&face) {
                BTreeSet::from([face])
            } else {
                BTreeSet::new()
            };
            (face, to)
        })
        .collect()
}

/// The largest distance of the bore's facet corners from the bore's radius, mm.
fn bore_error(solid: &Solid) -> f64 {
    let radius = solid.sketch.bore / 2.;
    solid
        .triangles
        .iter()
        .zip(&solid.face)
        .filter(|(_, c)| Face::from(**c) == BORE)
        .flat_map(|(t, _)| t.iter())
        .map(|&v| {
            let [x, y, _] = solid.xyz[v as usize];
            ((x * x + y * y).sqrt() - radius).abs()
        })
        .fold(0., f64::max)
}

fn said(m: &Match) -> String {
    match m {
        Match::Exact(face) => format!("the same {} face (exact)", name(*face)),
        Match::Split(faces) => format!(
            "split into {} (ambiguous)",
            faces
                .iter()
                .map(|&f| name(f))
                .collect::<Vec<_>>()
                .join(" and ")
        ),
        Match::Removed => "removed".to_string(),
        Match::Unknown => "unknown to the operation's map".to_string(),
    }
}

/// One feature of the history: `field=value`, applied to the sketch.
fn apply(sketch: &Sketch, op: &[u8]) -> Result<Product<Sketch>, String> {
    let text = std::str::from_utf8(op).map_err(|e| e.to_string())?;
    let (field, value) = text.split_once('=').ok_or("expected field=value")?;
    let value: f64 = value.parse().map_err(|_| "expected a number")?;
    let mut s = *sketch;
    match field {
        "width" => s.width = value,
        "depth" => s.depth = value,
        "height" => s.height = value,
        "bore" => s.bore = value,
        "fillet" => s.fillet = value,
        "shell" => s.shell = value,
        "top_scale" => s.top_scale = value,
        _ => return Err(format!("unknown feature {field}")),
    }
    let solid = Solid::build(s)?;
    Ok(Product {
        shape: s,
        bytes: solid.triangles.len() * 12 + solid.xyz.len() * 24,
    })
}

/// "Face references": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    let mut out = Vec::new();
    let mut ok = true;
    let built = |s: Sketch| Solid::build(s);
    let (Ok(start), Ok(resized), Ok(shelled)) = (
        built(BRACKET),
        built(Sketch {
            width: 100.,
            ..BRACKET
        }),
        built(Sketch {
            width: 100.,
            shell: 2.,
            ..BRACKET
        }),
    ) else {
        return ("Face references: the bracket did not build".into(), out);
    };

    // A reference to the bore, followed through a resize.
    let resize = [face_map(&start, &resized)];
    let bore = trace(BORE, &resize);
    ok &= bore == Match::Exact(BORE) && bore_error(&resized) < 1e-9;
    out.push(format!(
        "Selected the bore face · resized the bracket 80 → 100 mm · after the rebuild: {} · its facets {:.6} mm from the 5 mm radius",
        said(&bore),
        bore_error(&resized)
    ));

    // A reference to the top, split by the pocket shell, repaired before use.
    let ops = [face_map(&start, &resized), face_map(&resized, &shelled)];
    let top = trace(TOP, &ops);
    ok &= matches!(top, Match::Split(_));
    out.push(format!(
        "Selected the top face · resized, then a 2 mm pocket shell · after the rebuild: {}",
        said(&top)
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
    let wrong = top.repair(WALL);
    ok &= wrong.is_none();
    out.push(format!(
        "Repair with the wall: {}",
        match wrong {
            Some(f) => format!("accepted as {}", name(f)),
            None => "refused, not a candidate of the split".to_string(),
        }
    ));
    let repaired = top.repair(TOP);
    ok &= repaired == Some(TOP);
    out.push(format!(
        "Repair with the top: {}",
        match repaired {
            Some(f) => format!("the {} rim, used by the next feature", name(f)),
            None => "refused".to_string(),
        }
    ));
    let gone = trace(LEDGE, &[face_map(&shelled, &resized)]);
    out.push(format!(
        "The pocket's ledge after the shell is taken away: {}",
        said(&gone)
    ));

    // A ten-feature history through the cache: the last feature edited is evaluated alone.
    let mut features: Vec<Vec<u8>> = [
        "width=90",
        "depth=45",
        "height=10",
        "bore=12",
        "fillet=4",
        "shell=2",
        "top_scale=1.1",
        "width=96",
        "depth=48",
        "bore=14",
    ]
    .iter()
    .map(|f| f.as_bytes().to_vec())
    .collect();
    let mut cache = Cache::new(4 << 20, 3);
    let base = Arc::new(Product {
        shape: BRACKET,
        bytes: 64,
    });
    let source = *blake3::hash(b"stage 060 bracket history").as_bytes();
    let full = cache.rebuild(source, base.clone(), &features, || false, apply);
    let Some(last) = features.last_mut() else {
        return ("Face references: no history".into(), out);
    };
    *last = b"bore=16".to_vec();
    let edited = cache.rebuild(source, base.clone(), &features, || false, apply);
    match (&full, &edited) {
        (Ok((_, first)), Ok((product, again))) => {
            ok &= *first == 10 && *again == 1 && product.shape.bore == 16.;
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
    let mut checks = 0;
    let cancelled = cache.rebuild(
        *blake3::hash(b"another history").as_bytes(),
        base,
        &features,
        || {
            checks += 1;
            checks > 4
        },
        apply,
    );
    let refused = matches!(cancelled, Err(Error::Cancelled));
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
