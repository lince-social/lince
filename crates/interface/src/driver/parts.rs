//! The Laboratory's parts catalogue (Workspace stage 113): the Lince parts fixture of
//! `lince-ecad` (a KiCad database library over a SQLite file, with KiCad symbol and footprint
//! files, 3D models and SPICE models) built in a scratch directory and opened read-only. A typed
//! search (Resistance 9.5 kΩ to 10.5 kΩ) finds one resistor; it is fetched, its pins, pads, roles,
//! model pins and per-artifact rights listed, placed in a circuit through a normal edit, and its
//! locally permitted closure saved, the catalogue closed and its directory removed, and the
//! closure reopened offline. The LED's missing cathode model pin and its model that may not be
//! passed on, the pin header's land the importer does not take and a search in the wrong unit
//! are said in lines of their own. Nothing is kept: the scratch directory goes with the run.

use std::collections::BTreeMap;

use lince_ecad::catalogue::{
    self, Catalogue, Entry, Inspection, ModelPin, Package, Quantity, Query, Range, Unit, fixture,
};
use lince_ecad::{Board, Design, Document, Instance, Module, Pin};

/// The panel's button.
pub const TITLE: &str = "Parts catalogue";
/// The status while the run is under way.
pub const WORKING: &str = "Parts catalogue: building the fixture catalogue and searching it…";
/// The status when the run's thread could not start.
pub const NO_THREAD: &str = "Parts catalogue: the run could not start.";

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

fn short(revision: &str) -> &str {
    revision.get(..19).unwrap_or(revision)
}

/// A part's row and inspection, in lines.
fn describe(lines: &mut Vec<String>, entry: &Entry, inspection: &Inspection) {
    lines.push(format!(
        "{} · {} / {} · revision {}",
        entry.key,
        entry.symbol,
        entry.footprint,
        entry.revision.as_deref().unwrap_or("not stated")
    ));
    for p in &entry.parameters {
        lines.push(format!(
            "{}: {} · from {} {}",
            p.name,
            p.describe(),
            p.provenance.library,
            p.provenance.key
        ));
    }
    for p in &inspection.pins {
        let role = match &p.role {
            Some(role) => format!("{role:?}"),
            None => format!("{} (unsupported)", p.kind),
        };
        let model = match &p.model_pin {
            ModelPin::Mapped(m) => m.as_str(),
            ModelPin::Missing => "missing",
            ModelPin::NoModel => "no model",
        };
        lines.push(format!(
            "Pin {} {} · terminal {} · pad {} · {role} · model pin {model}",
            p.symbol_pin,
            p.name,
            p.terminal,
            p.pad.as_deref().unwrap_or("none")
        ));
    }
    for a in &inspection.artifacts {
        lines.push(format!("{} · {}", a.label(), a.rights.describe()));
    }
    for n in &inspection.notices {
        lines.push(format!("Notice: {n}"));
    }
}

/// An empty circuit to place the part in: one module on a 30 × 14 mm board.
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
        nets: BTreeMap::new(),
        wires: BTreeMap::new(),
        board: Board {
            min: [0, 0],
            max: [30_000_000, 14_000_000],
            copper: BTreeMap::new(),
        },
    }
}

async fn run(lines: &mut Vec<String>) -> Result<String, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let dbl = fixture::build(dir.path()).await?;
    let mut cat = Catalogue::open(&dbl, fixture::profile()?, fixture::roots(dir.path())).await?;
    let parts: u64 = cat.libraries.iter().map(|l| l.rows).sum();
    lines.push(format!(
        "Catalogue {} · {} libraries · {parts} parts · read-only · {}",
        cat.name,
        cat.libraries.len(),
        short(&cat.revision)
    ));
    for l in &cat.libraries {
        for u in &l.unavailable {
            lines.push(format!("{}: field {u} unavailable", l.name));
        }
    }

    // A typed search, then the part it found fetched and inspected.
    let query = Query {
        parameter: Some(Range {
            name: "Resistance".into(),
            min: Some(Quantity::new(9.5e3, Unit::Ohm)),
            max: Some(Quantity::new(10.5e3, Unit::Ohm)),
        }),
        ..Query::default()
    };
    let page = cat.search(&query).await?;
    lines.push(format!(
        "Search Resistance 9.5 kΩ to 10.5 kΩ: {} of {} scanned",
        page.matches, page.scanned
    ));
    let found = page.hits.first().ok_or("no resistor in range")?;
    let fetched = cat.fetch(&found.entry.library, &found.entry.key).await?;
    describe(lines, &fetched.entry, &fetched.inspection);
    let key = fetched.entry.key.clone();
    let part = fetched
        .part
        .clone()
        .map_err(|e| format!("{key} is not importable: {e}"))?;

    // Placed in a circuit through a normal edit.
    let mut doc = Document::new(113, circuit())?;
    doc.edit(1, |d| {
        catalogue::place(
            d,
            1,
            part.clone(),
            1,
            Instance {
                part: 1,
                module: 1,
                label: "R1".into(),
                schematic_at: [10_000_000, 5_000_000],
                board_at: [15_000_000, 7_000_000],
                quarter_turns: 0,
            },
        )
    })?;
    let pin = Pin {
        instance: 1,
        terminal: 1,
    };
    let selected = doc
        .design()
        .select(pin)
        .ok_or("the placed pin is not selectable")?;
    lines.push(format!(
        "Placed {key} as R1 · document revision {} · pin {} → pad {} → model pin {}",
        doc.revision(),
        selected.symbol_pin,
        selected.footprint_pad,
        selected.model_pin.unwrap_or("none")
    ));

    // Its locally permitted closure.
    let package = fetched.package();
    let saved = package.save()?;
    lines.push(format!(
        "Closure: {} files kept locally ({} bytes saved), {} shareable",
        package.files.len(),
        saved.len(),
        package.shareable().count()
    ));
    for n in package.not_shareable() {
        lines.push(format!("Kept, not shareable: {n}"));
    }
    for w in &package.withheld {
        lines.push(format!("Withheld: {w}"));
    }

    // A polarized part whose model misses a pin, and a part the importer does not take.
    let led = cat.fetch("Diodes", "LED-RED-0603").await?;
    describe(lines, &led.entry, &led.inspection);
    let header = cat.fetch("Connectors", "CONN-1X02-254").await?;
    lines.push(match &header.part {
        Ok(_) => format!("{}: importable", header.entry.key),
        Err(e) => format!("{}: inspectable, not importable: {e}", header.entry.key),
    });
    let wrong = Query {
        parameter: Some(Range {
            name: "Resistance".into(),
            min: Some(Quantity::new(1.0, Unit::Volt)),
            max: None,
        }),
        ..Query::default()
    };
    lines.push(match cat.search(&wrong).await {
        Err(e) => format!("Search Resistance in volts: refused, {e}"),
        Ok(p) => format!("Search Resistance in volts: {} matches", p.matches),
    });
    cat.close().await?;
    drop(dir);

    // Offline: the catalogue and its files are gone.
    let reopened = Package::reopen(&saved)?;
    let again = reopened.part()?;
    let same = serde_json::to_value(&again).ok() == serde_json::to_value(&part).ok();
    lines.push(format!(
        "Reopened offline without the catalogue: {} terminals, {}",
        again.terminals.len(),
        if same {
            "the same part"
        } else {
            "a different part"
        }
    ));
    if !same {
        return Err(format!("{key}'s closure reopened as a different part"));
    }
    Ok(format!(
        "{TITLE}: placed {key} and reopened its closure offline"
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_showcase_places_the_part_and_reopens_its_closure_offline() {
        let (status, lines) = super::showcase();
        assert_eq!(
            status, "Parts catalogue: placed R-10K-0805 and reopened its closure offline",
            "{lines:#?}"
        );
        for line in [
            "Search Resistance 9.5 kΩ to 10.5 kΩ: 1 of 6 scanned",
            "Notice: 3D model Lince_Round.3dshapes/R_0805_Round.wrl: redistribution not stated",
            "Kept, not shareable: 3D model Lince_Round.3dshapes/R_0805_Round.wrl: redistribution not stated",
            "Notice: symbol pin 1 (K) has no model pin",
            "Search Resistance in volts: refused, incompatible unit: Resistance is in Ω, the query is in V",
            "Reopened offline without the catalogue: 2 terminals, the same part",
        ] {
            assert!(lines.iter().any(|l| l == line), "{line}\n{lines:#?}");
        }
    }
}
