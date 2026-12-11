//! The Laboratory's molecule bench (Workspace stage 049): a molecule edited as a structure on the
//! bounded MDL V2000 fixture of `lince-specimen` (C bonded to O and to N-15, one opaque SDF
//! property). The C–O bond is edited from single to double and the record exported: only that
//! field changes. The export is reopened and its atom and bond rows reordered; the selected atoms
//! are found again by graph matching. A symmetric record needs a repair, a wedge is retained and
//! reported for review, and a query bond and a V3000 table are refused.

pub(crate) mod atoms;

use lince_specimen::mol::{self, AtomId, BondId, Molecule};
use lince_specimen::{Source, element_symbol};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Molecule structure";

const FIXTURE: &str = include_str!("../../../specimen/tests/data/example.sdf");

fn export(source: &Source<'_>) -> Result<String, String> {
    let mut out = Vec::new();
    source.write_to(&mut out).map_err(|e| e.to_string())?;
    String::from_utf8(out).map_err(|e| e.to_string())
}

/// "C1", "O2", "N3": an atom by its element and its row in the record.
fn atom(m: &Molecule<'_>, id: AtomId) -> String {
    let z = m.atoms().species.get(id.0).copied().unwrap_or(0);
    format!("{}{}", element_symbol(z).unwrap_or("?"), id.0 + 1)
}

/// The record with its atom rows 1 and 2 swapped and its bond rows renumbered to match.
fn reordered(text: &str) -> String {
    let mut rows: Vec<String> = text.lines().map(str::to_owned).collect();
    rows.swap(4, 5);
    let renumber = |n: &str| {
        match n.trim() {
            "1" => "2",
            "2" => "1",
            other => other,
        }
        .to_owned()
    };
    for row in &mut rows[7..9] {
        let (a, b, rest) = (
            renumber(&row[0..3]),
            renumber(&row[3..6]),
            row[6..].to_owned(),
        );
        *row = format!("{a:>3}{b:>3}{rest}");
    }
    let mut out = rows.join("\n");
    out.push('\n');
    out
}

fn run() -> Result<(String, Vec<String>), String> {
    let mut lines = Vec::new();
    let records = mol::read_sdf(FIXTURE)?;
    let mut m = mol::select_conformer(&records, "example")?.clone();
    let n = m.atoms().species.len();
    let all: Vec<String> = (0..n).map(|i| atom(&m, AtomId(i))).collect();
    lines.push(format!(
        "Opened conformer “example” · atoms {} · {} bonds · N3 isotope {}",
        all.join(", "),
        (0..n)
            .flat_map(|i| (i + 1..n).map(move |j| (i, j)))
            .filter(|&(i, j)| m
                .bond_order(BondId::between(AtomId(i), AtomId(j)))
                .is_some())
            .count(),
        m.isotope(AtomId(2)).unwrap_or(0)
    ));

    // The bond edit, exported with every other byte as it was.
    let co = BondId::between(AtomId(0), AtomId(1));
    let before = m.bond_order(co).ok_or("no C–O bond")?;
    m.set_bond_order(co, 2)?;
    let edited = export(&m.source)?;
    let only = edited == FIXTURE.replace("  1  2  1  0", "  1  2  2  0");
    lines.push(format!(
        "Bond {}–{} order {before} → {} · {}",
        atom(&m, AtomId(0)),
        atom(&m, AtomId(1)),
        m.bond_order(co).unwrap_or(0),
        if only {
            "the export differs from the source in that field alone"
        } else {
            "the export changed other bytes"
        }
    ));

    // Reopened from the export, its rows reordered: the selected atoms found again.
    let moved = reordered(&edited);
    let reopened = mol::read_mol(&moved)?;
    let kept = moved.contains("external metadata");
    let map = m.match_reordered(&reopened)?;
    let found: Vec<String> = [AtomId(0), AtomId(1)]
        .iter()
        .map(|&a| format!("{} → row {}", atom(&m, a), map[a.0].0 + 1))
        .collect();
    lines.push(format!(
        "Reopened with atom rows 1 and 2 swapped: selected {} · bond order {} · N3 isotope {} · SDF property {}",
        found.join(", "),
        reopened
            .bond_order(BondId::between(map[0], map[1]))
            .unwrap_or(0),
        reopened.isotope(map[2]).unwrap_or(0),
        if kept { "kept" } else { "lost" }
    ));

    // A record whose two ends cannot be told apart: a repair, not a guess.
    let symmetric = FIXTURE
        .replace(" O   ", " N   ")
        .replace("M  ISO  1   3  15\n", "");
    let twin = mol::read_mol(&symmetric)?;
    lines.push(format!(
        "N–C–N record: {}",
        match twin.match_reordered(&twin) {
            Ok(_) => "matched".to_owned(),
            Err(e) => e,
        }
    ));

    // A wedge: retained in the bytes, reported for review.
    let stereo = FIXTURE.replace("  1  2  1  0", "  1  2  1  6");
    let wedge = mol::read_mol(&stereo)?;
    let unchanged = export(&wedge.source)? == stereo;
    lines.push(format!(
        "Wedge on C1–O2: {} · {}",
        wedge
            .diagnostics
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(" · "),
        if unchanged {
            "exported unchanged"
        } else {
            "the export lost it"
        }
    ));

    // What the subset does not take.
    let query = FIXTURE.replace("  1  2  1  0", "  1  2  8  0");
    lines.push(format!(
        "Query bond order 8: {}",
        mol::read_mol(&query).map_or_else(|e| format!("refused · {e}"), |_| "read".into())
    ));
    let v3000 = FIXTURE.replace("V2000", "V3000");
    lines.push(format!(
        "V3000 table: {}",
        mol::read_mol(&v3000).map_or_else(|e| format!("refused · {e}"), |_| "read".into())
    ));

    let status = if only && kept && map == [AtomId(1), AtomId(0), AtomId(2)] && unchanged {
        "Molecule structure: bond edited and exported, reopened and matched after reordering; stereo reported for review"
    } else {
        "Molecule structure: a check did not hold"
    };
    Ok((status.to_owned(), lines))
}

/// "Molecule structure": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    run().unwrap_or_else(|e| (format!("Molecule structure: {e}"), Vec::new()))
}

pub(super) fn show(w: &mut lince_content::world::World, parent: lince_content::rows::NodeIdx) {
    use lince_content::reactive::RtExt;
    use lince_controls::look;
    let Ok(records) = mol::read_sdf(FIXTURE) else {
        return;
    };
    let Ok(m) = mol::select_conformer(&records, "example") else {
        return;
    };
    let cloud = atoms::pack(m.atoms());
    let names: Vec<_> = (0..cloud.rows.len()).map(|i| atom(m, AtomId(i))).collect();
    let chosen = w.signal(0usize);
    atoms::show(
        w,
        parent,
        move |w| {
            let i = w.get(chosen) as u32;
            Some((cloud.clone(), i..i + 1))
        },
        move |w, i| w.set(chosen, i),
    );
    look::status(w, parent, "Selected atom", move |w| {
        let i = w.get(chosen);
        format!("Selected {}", names[i]).into()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bench_edits_reopens_and_matches() {
        let (status, lines) = bench();
        assert_eq!(
            status,
            "Molecule structure: bond edited and exported, reopened and matched after reordering; stereo reported for review"
        );
        assert_eq!(
            lines,
            [
                "Opened conformer “example” · atoms C1, O2, N3 · 2 bonds · N3 isotope 15",
                "Bond C1–O2 order 1 → 2 · the export differs from the source in that field alone",
                "Reopened with atom rows 1 and 2 swapped: selected C1 → row 2, O2 → row 1 · bond order 2 · N3 isotope 15 · SDF property kept",
                "N–C–N record: graph-equivalent or unresolved atoms; selection requires repair",
                "Wedge on C1–O2: Bond stereo retained as source data; stereo editing and correspondence require review · exported unchanged",
                "Query bond order 8: refused · query bond order unsupported",
                "V3000 table: refused · only V2000 connection tables are supported",
            ]
        );
    }
}
