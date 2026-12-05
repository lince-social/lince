//! The Laboratory's library part update (Workspace stage 114): the Lince parts fixture of
//! `lince-ecad` built in a scratch directory, its red LED fetched, its closure pinned and forked
//! locally, and the part placed twice (D1 and D2, both cathodes on GND). One local mapping is
//! changed (the cathode to model pin K), then the fixture's upstream revision 2 is published (pins
//! renamed, `Sim.Pins` swapped) and fetched, and the three revisions are reviewed field by field:
//! taken from upstream, kept local, conflict. The accept is refused until the conflict is settled
//! and while the merged mapping maps one model pin twice; the accept writes one revision both
//! instances see, and its undo is a new revision that restores the local mapping and the pinned
//! revision. Nothing is kept: the scratch directory goes with the run.

use std::collections::{BTreeMap, BTreeSet};

use lince_ecad::catalogue::{
    self, Catalogue, Choice, Fork, Key, LocalEdit, Package, PinField, Review, fixture,
};
use lince_ecad::{Board, Design, Document, Instance, Module, Net, Pin};

/// The panel's button.
pub const TITLE: &str = "Update a library part";
/// The status while the run is under way.
pub const WORKING: &str = "Update a library part: pinning, forking and refreshing the LED…";
/// The status when the run's thread could not start.
pub const NO_THREAD: &str = "Update a library part: the run could not start.";

const PART: u64 = 1;
const GND: u64 = 1;

/// The run: the status line and the lines under it. Blocks its thread (call it off the Content
/// thread).
pub fn showcase() -> (String, Vec<String>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => return (format!("{TITLE}: {e}"), Vec::new()),
    };
    let mut lines = Vec::new();
    match runtime.block_on(run(&mut lines)) {
        Ok(status) => (status, lines),
        Err(e) => (format!("{TITLE}: {e}"), lines),
    }
}

fn short(hash: &str) -> &str {
    hash.get(..19).unwrap_or(hash)
}

/// One module with a GND net on a 30 × 14 mm board.
fn circuit() -> Design {
    Design {
        parts: BTreeMap::new(),
        instances: BTreeMap::new(),
        modules: BTreeMap::from([(
            1,
            Module {
                parent: None,
                ports: BTreeMap::new(),
            },
        )]),
        nets: BTreeMap::from([(
            GND,
            Net {
                name: "GND".into(),
                pins: BTreeSet::new(),
            },
        )]),
        wires: BTreeMap::new(),
        board: Board {
            min: [0, 0],
            max: [30_000_000, 14_000_000],
            copper: BTreeMap::new(),
        },
    }
}

fn instance(label: &str, x: i64) -> Instance {
    Instance {
        part: PART,
        module: 1,
        label: label.into(),
        schematic_at: [x, 5_000_000],
        board_at: [x, 7_000_000],
        quarter_turns: 0,
    }
}

async fn led(dir: &std::path::Path) -> Result<Package, String> {
    let mut cat = Catalogue::open(
        &dir.join("parts.kicad_dbl"),
        fixture::profile()?,
        fixture::roots(dir),
    )
    .await?;
    let fetched = cat.fetch("Diodes", "LED-RED-0603").await?;
    cat.close().await?;
    Ok(fetched.package())
}

/// "pin 1 (CATHODE) → model pin K, pin 2 (ANODE) → model pin A", as the document holds the part.
fn mapping(doc: &Document) -> Result<String, String> {
    let part = doc
        .design()
        .parts
        .get(&PART)
        .ok_or("the part left the document")?;
    Ok(part
        .terminals
        .values()
        .map(|t| {
            format!(
                "pin {} ({}) → model pin {}",
                t.pin,
                t.label,
                t.model_pin.as_deref().unwrap_or("none")
            )
        })
        .collect::<Vec<_>>()
        .join(", "))
}

/// Both instances resolve the same model pins (one definition).
fn shared(doc: &Document) -> bool {
    [1, 2].into_iter().all(|terminal| {
        let of = |instance| {
            doc.design()
                .select(Pin { instance, terminal })
                .map(|s| s.model_pin.map(String::from))
        };
        of(1).is_some() && of(1) == of(2)
    })
}

fn review_lines(lines: &mut Vec<String>, review: &Review) {
    for c in &review.changes {
        lines.push(format!("Review: {}", c.describe()));
    }
    for r in &review.renamed {
        lines.push(format!("Renamed: {r}"));
    }
    for a in &review.added {
        lines.push(format!("Added: {a}"));
    }
    for r in &review.removed {
        lines.push(format!("Removed: {r}"));
    }
    for n in &review.notices {
        lines.push(format!("Notice: {n}"));
    }
    for p in review.problems() {
        lines.push(format!("Problem: {p}"));
    }
}

async fn run(lines: &mut Vec<String>) -> Result<String, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    fixture::build(dir.path()).await?;

    // Pinned and forked.
    let mut fork = Fork::new(led(dir.path()).await?)?;
    let pin = fork.pin();
    lines.push(format!(
        "Pinned {} at revision {} · catalogue {}",
        pin.source,
        pin.revision,
        short(&pin.catalogue_revision)
    ));
    for (kind, path, sha) in &pin.files {
        lines.push(format!("Pinned {} {path} · {}", kind.name(), short(sha)));
    }

    // Two instances of one definition, both cathodes on GND.
    let part = fork.part()?;
    let mut doc = Document::new(114, circuit())?;
    doc.edit(1, |d| {
        catalogue::place(d, PART, part.clone(), 1, instance("D1", 10_000_000))?;
        catalogue::place(d, PART, part.clone(), 2, instance("D2", 20_000_000))?;
        d.connect(
            Pin {
                instance: 1,
                terminal: 1,
            },
            GND,
        )?;
        d.connect(
            Pin {
                instance: 2,
                terminal: 1,
            },
            GND,
        )
    })?;
    lines.push(format!(
        "Placed D1 and D2 from one definition · document revision {} · {}",
        doc.revision(),
        mapping(&doc)?
    ));

    // One local mapping.
    let revision = fork.edit(
        &mut doc,
        PART,
        LocalEdit::ModelPin {
            pin: "1".into(),
            model_pin: Some("K".into()),
        },
    )?;
    for c in fork.local_changes() {
        lines.push(format!("Local fork: {c} · document revision {revision}"));
    }
    if !shared(&doc) {
        return Err("D1 and D2 no longer share their definition".into());
    }

    // The source publishes revision 2; the part is fetched again and reviewed.
    fixture::upstream(dir.path()).await?;
    let upstream = led(dir.path()).await?;
    lines.push(format!(
        "Upstream {} revision {} fetched",
        upstream.entry.key,
        upstream.entry.revision.as_deref().unwrap_or("not stated")
    ));
    let mut review = fork.review(&upstream, &doc, PART)?;
    review_lines(lines, &review);
    match fork.accept(review.clone(), &mut doc) {
        Err(e) => lines.push(format!("Accept refused: {e}")),
        Ok(_) => return Err("an unsettled conflict was accepted".into()),
    }

    // Settled for the local cathode; upstream's swapped anode would map K twice.
    let model = |p: &str| Key::Pin(p.into(), PinField::ModelPin);
    review.choose(&model("1"), Choice::Local)?;
    lines.push("Chosen: local for pin 1 model pin".into());
    for p in review.problems() {
        lines.push(format!("Problem: {p}"));
    }
    review.choose(&model("2"), Choice::Local)?;
    lines.push("Chosen: local for pin 2 model pin".into());
    let preview = review.preview()?;
    lines.push(format!(
        "Preview, unpublished: version {} · document still at revision {}",
        preview.version,
        doc.revision()
    ));
    let accepted = fork.accept(review, &mut doc)?;
    if !shared(&doc) {
        return Err("D1 and D2 no longer share their definition".into());
    }
    let on_gnd = [1, 2].into_iter().all(|instance| {
        doc.design()
            .select(Pin {
                instance,
                terminal: 1,
            })
            .is_some_and(|s| s.net == Some(GND))
    });
    lines.push(format!(
        "Accepted as document revision {}: D1 and D2 {}",
        accepted.revision,
        mapping(&doc)?
    ));
    lines.push(format!(
        "Pinned revision {} · version {} · {}",
        fork.pin().revision,
        accepted.part.version,
        if on_gnd {
            "both cathodes still on GND"
        } else {
            "a cathode left GND"
        }
    ));
    for c in fork.local_changes() {
        lines.push(format!("Kept local: {c}"));
    }

    // Undone as a new revision.
    let revision = fork.undo(accepted, &mut doc)?;
    lines.push(format!(
        "Undone as document revision {revision}: pinned revision {}, {}",
        fork.pin().revision,
        mapping(&doc)?
    ));
    if !on_gnd {
        return Err("a cathode left GND".into());
    }
    drop(dir);
    Ok(format!(
        "{TITLE}: kept the local mapping over upstream revision 2, then undid it"
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_showcase_settles_the_conflict_accepts_and_undoes() {
        let (status, lines) = super::showcase();
        assert_eq!(
            status,
            "Update a library part: kept the local mapping over upstream revision 2, then undid it",
            "{lines:#?}"
        );
        for line in [
            "Local fork: pin 1 model pin: pinned none → local K · document revision 3",
            "Review: pin 1 model pin: pinned none · upstream A · local K · conflict: choose upstream or local",
            "Review: pin 2 model pin: pinned A · upstream K · local A · taken from upstream",
            "Renamed: pin 1 renamed K → CATHODE upstream: still terminal 1, matched by its number, not its name",
            "Accept refused: choose upstream or local for pin 1 model pin",
            "Problem: model pin K is mapped from pins 1 and 2",
            "Accepted as document revision 4: D1 and D2 pin 1 (CATHODE) → model pin K, pin 2 (ANODE) → model pin A",
            "Pinned revision 2 · version 2 + local · both cathodes still on GND",
            "Undone as document revision 5: pinned revision 1, pin 1 (K) → model pin K, pin 2 (A) → model pin A",
        ] {
            assert!(lines.iter().any(|l| l == line), "{line}\n{lines:#?}");
        }
    }
}
