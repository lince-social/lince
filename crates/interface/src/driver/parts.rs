//! The Laboratory's parts catalogue (Workspace stage 113), over the library a person opened.
//!
//! **No sample library ships.** A library is opened in Ailuros Project (Library → `Open parts
//! library`): the person grants its folder, and a local copy of what it names is made through that
//! grant ([`lince_ecad::catalogue::mirror`]). Every copy opened in this program is kept here
//! ([`opened`], [`copies`]) for as long as the program runs, so this showcase, the library part
//! update ([`super::part_update`]) and the op amp reference (`panel/opamp.rs`) read the libraries
//! the person opened, and say so when there is none.
//!
//! The run: the newest copy opened read-only, its first typed parameter searched (or every row,
//! when its profile types none), the first importable hit fetched and inspected — its pins, pads,
//! roles, model pins and per-artifact rights listed — placed in a circuit through a normal edit,
//! and its locally permitted closure saved, the catalogue closed, and the closure reopened
//! offline. Every other hit on the page is said importable or why not, and a search of the typed
//! parameter in another unit is refused. Nothing is kept.
//!
//! The Lince parts sample is regression input only ([`samples`]): the cases place it in their
//! own HOME, and the tests below in a scratch directory.

pub(crate) mod models;
pub(crate) mod samples;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use lince_ecad::catalogue::{
    self, Catalogue, Entry, Inspection, ModelPin, PAGE_LIMIT, Package, Quantity, Query, Range,
    Unit, mirror,
};
use lince_ecad::{Board, Design, Document, Instance, Module, Pin};

/// The panel's button.
pub const TITLE: &str = "Parts catalogue";
/// The status while the run is under way.
pub const WORKING: &str = "Parts catalogue: searching the parts library opened in Ailuros Project…";
/// The status when the run's thread could not start.
pub const NO_THREAD: &str = "Parts catalogue: the run could not start.";
/// What the showcases say when no library was opened.
pub const NONE_OPENED: &str = "open a parts library in Ailuros Project first (Library → Open parts \
     library); Lince ships no sample library";

/// The copies kept at once; opening one more lets the oldest go.
const MAX_COPIES: usize = 8;

/// One local copy of a library a person opened.
#[derive(Clone, Debug)]
pub(crate) struct LibraryCopy {
    /// The granted folder's name, as the picker gave it: never a path.
    pub(crate) folder: String,
    /// The file that names the library in it ([`mirror::Named`]).
    pub(crate) file: String,
    /// The copy; it goes when its last holder lets it go.
    pub(crate) dir: Arc<tempfile::TempDir>,
    /// The catalogue's name and revision when it was opened.
    pub(crate) catalogue: String,
    pub(crate) revision: String,
}

impl LibraryCopy {
    /// The copy opened read-only.
    pub(crate) async fn open(&self) -> Result<Catalogue, String> {
        mirror::open(self.dir.path(), &self.file).await
    }
}

/// Every library opened in this program, oldest first. A library is opened by a person's grant
/// on the Content thread and read by the showcases on threads of their own, so it is shared here.
static OPENED: Mutex<Vec<LibraryCopy>> = Mutex::new(Vec::new());

/// Keeps `copy` as the newest library opened.
pub(crate) fn opened(copy: LibraryCopy) {
    if let Ok(mut all) = OPENED.lock() {
        all.push(copy);
        let extra = all.len().saturating_sub(MAX_COPIES);
        all.drain(..extra);
    }
}

/// Every library opened in this program, oldest first.
pub(crate) fn copies() -> Vec<LibraryCopy> {
    OPENED.lock().map(|all| all.clone()).unwrap_or_default()
}

/// The run: the status line and the lines under it. Blocks its thread (call it off the Content
/// thread).
pub fn showcase() -> (String, Vec<String>) {
    match copies().pop() {
        None => (format!("{TITLE}: {NONE_OPENED}"), Vec::new()),
        Some(copy) => showcase_on(&copy),
    }
}

/// The run over `copy`.
pub(crate) fn showcase_on(copy: &LibraryCopy) -> (String, Vec<String>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => return (format!("{TITLE}: {e}"), Vec::new()),
    };
    let mut lines = Vec::new();
    match runtime.block_on(run(copy, &mut lines)) {
        Ok(status) => (status, lines),
        Err(e) => (format!("{TITLE}: {e}"), lines),
    }
}

fn short(revision: &str) -> &str {
    revision.get(..19).unwrap_or(revision)
}

/// A part's row and inspection, in lines.
pub(crate) fn describe(lines: &mut Vec<String>, entry: &Entry, inspection: &Inspection) {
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

/// The first typed parameter `cat`'s profile gives, with its unit.
fn typed(cat: &Catalogue) -> Option<(String, Unit)> {
    cat.profile()
        .parameters
        .first()
        .map(|p| (p.field.clone(), p.unit))
}

async fn run(copy: &LibraryCopy, lines: &mut Vec<String>) -> Result<String, String> {
    let mut cat = copy.open().await?;
    let parts: u64 = cat.libraries.iter().map(|l| l.rows).sum();
    lines.push(format!(
        "Catalogue {} · {} libraries · {parts} parts · read-only · {} · a copy of {}",
        cat.name,
        cat.libraries.len(),
        short(&cat.revision),
        copy.folder
    ));
    for l in &cat.libraries {
        for u in &l.unavailable {
            lines.push(format!("{}: field {u} unavailable", l.name));
        }
    }

    // A typed search (every row when the profile types no field), then the first part it found
    // that imports fetched and inspected.
    let parameter = typed(&cat);
    let query = Query {
        parameter: parameter.as_ref().map(|(name, _)| Range {
            name: name.clone(),
            min: None,
            max: None,
        }),
        limit: PAGE_LIMIT,
        ..Query::default()
    };
    let page = cat.search(&query).await?;
    lines.push(format!(
        "Search {}: {} of {} scanned",
        parameter
            .as_ref()
            .map_or("every part", |(name, _)| name.as_str()),
        page.matches,
        page.scanned
    ));
    let mut chosen = None;
    for hit in &page.hits {
        let fetched = cat.fetch(&hit.entry.library, &hit.entry.key).await?;
        match (&fetched.part, &chosen) {
            (Ok(_), None) => chosen = Some(fetched),
            (Ok(_), Some(_)) => lines.push(format!("{}: importable", fetched.entry.key)),
            (Err(e), _) => lines.push(format!(
                "{}: inspectable, not importable: {e}",
                fetched.entry.key
            )),
        }
    }
    let fetched = chosen.ok_or("no part on the first page imports")?;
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
            Instance::placed(
                1,
                1,
                "U1".into(),
                [10_000_000, 5_000_000],
                [15_000_000, 7_000_000],
            ),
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
        "Placed {key} as U1 · document revision {} · pin {} → pad {} → model pin {}",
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

    // The typed parameter in another unit is refused.
    if let Some((name, unit)) = &parameter {
        let other = if *unit == Unit::Volt {
            Unit::Ohm
        } else {
            Unit::Volt
        };
        let wrong = Query {
            parameter: Some(Range {
                name: name.clone(),
                min: Some(Quantity::new(1.0, other)),
                max: None,
            }),
            ..Query::default()
        };
        lines.push(match cat.search(&wrong).await {
            Err(e) => format!("Search {name} in {}: refused, {e}", other.symbol()),
            Ok(p) => format!("Search {name} in {}: {} matches", other.symbol(), p.matches),
        });
    }
    cat.close().await?;

    // Offline: nothing of the catalogue is read again.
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
        "{TITLE}: placed {key} from {} and reopened its closure offline",
        copy.catalogue
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_that_holds_no_library_opens_nothing() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let empty = LibraryCopy {
            folder: "empty".into(),
            file: "parts.kicad_dbl".into(),
            dir: Arc::new(dir),
            catalogue: "none".into(),
            revision: "none".into(),
        };
        let mut lines = Vec::new();
        assert!(runtime.block_on(run(&empty, &mut lines)).is_err());
        assert!(lines.is_empty());
    }

    #[test]
    fn the_showcase_places_a_part_of_the_opened_library_and_reopens_its_closure_offline() {
        let copy = samples::copy(false).unwrap();
        let (status, lines) = showcase_on(&copy);
        assert_eq!(
            status, "Parts catalogue: placed R-100K-0805 from Lince parts and reopened its closure offline",
            "{lines:#?}"
        );
        for line in [
            "Search Resistance: 3 of 6 scanned",
            "R-10K-0805: importable",
            "Notice: 3D model Lince_Round.3dshapes/R_0805_Round.wrl: redistribution not stated",
            "Kept, not shareable: 3D model Lince_Round.3dshapes/R_0805_Round.wrl: redistribution not stated",
            "Search Resistance in V: refused, incompatible unit: Resistance is in Ω, the query is in V",
            "Reopened offline without the catalogue: 2 terminals, the same part",
        ] {
            assert!(lines.iter().any(|l| l == line), "{line}\n{lines:#?}");
        }
    }
}
