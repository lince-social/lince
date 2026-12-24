use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::bench::parse_quantity;
use lince_ailuros_project::parts as kept;
use lince_ailuros_project::session::Edit;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::catalogue::{
    self, Choice, Fork, LocalEdit, Package, Query, Range, Review, mirror,
};
use lince_ecad::{Board, Design, Document, Instance, Module};

use super::super::{Ask, Castle, Shared, apply_edit, fetch_then, pick, view_of};
use super::field;
use crate::driver::parts::{self as showcases, LibraryCopy};

const PART: u64 = 1;

#[derive(Default)]
pub(crate) struct Parts {
    asked: RefCell<Option<String>>,
    requests: Requests,
    making: RefCell<Option<Rc<Making>>>,
    generation: Cell<u64>,
    copy: RefCell<Option<LibraryCopy>>,
    found: RefCell<Option<Result<Vec<String>, String>>>,
    range: RefCell<Option<((String, String), String)>>,
    inspected: RefCell<Option<(Vec<String>, Package)>>,
    review: RefCell<Option<Pending>>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Reading {
    Open,
    Search,
    Inspect,
    Review,
}

#[derive(Default)]
struct Requests(RefCell<BTreeMap<Reading, Arc<()>>>);

impl Requests {
    fn begin(&self, kind: Reading) -> Arc<()> {
        let id = Arc::new(());
        self.0.borrow_mut().insert(kind, id.clone());
        id
    }

    fn complete(&self, kind: Reading, id: &Arc<()>) -> bool {
        let mut requests = self.0.borrow_mut();
        if requests.get(&kind).is_some_and(|current| Arc::ptr_eq(current, id)) {
            requests.remove(&kind);
            true
        } else {
            false
        }
    }

    fn cancel(&self, kind: Reading) {
        self.0.borrow_mut().remove(&kind);
    }

    fn reset(&self) {
        self.0.borrow_mut().clear();
    }
}

struct Making {
    generation: u64,
    source: String,
    folder: String,
    file: String,
    dir: Arc<tempfile::TempDir>,
    tried: RefCell<BTreeSet<String>>,
}

struct Pending {
    path: String,
    bytes: Vec<u8>,
    fork: Fork,
    review: Review,
    doc: Document,
}

fn held(fork: &Fork) -> Result<Document, String> {
    let design = Design {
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
    };
    let mut doc = Document::new(PART, design)?;
    let part = fork.part()?;
    doc.edit(1, |d| {
        catalogue::place(
            d,
            PART,
            part.clone(),
            1,
            Instance::placed(
                PART,
                1,
                "U1".into(),
                [10_000_000, 5_000_000],
                [15_000_000, 7_000_000],
            ),
        )
    })?;
    Ok(doc)
}

fn named_part(text: &str) -> Result<(String, String), String> {
    let (library, key) = text
        .trim()
        .split_once('/')
        .ok_or_else(|| format!("{text:?} is not Library/Key, as a search hit names a part"))?;
    if library.trim().is_empty() || key.trim().is_empty() {
        return Err(format!("{text:?} names no library or no key"));
    }
    Ok((library.trim().to_owned(), key.trim().to_owned()))
}

fn matches_part(named: &str, package: &Package) -> bool {
    named_part(named).is_ok_and(|(library, key)| {
        package.entry.library == library && package.entry.key == key
    })
}

fn correct_field(
    fork: &mut Fork,
    name: &str,
    typed: Option<&str>,
) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.chars().any(char::is_control)
        || name.chars().count() > catalogue::FIELD_CHARS
    {
        return Err("Enter the name of one catalogue field.".into());
    }
    let key = catalogue::Key::Field(name.into());
    let value = match typed.map(str::trim) {
        Some("") => return Err("Enter a local value or use Restore pinned field.".into()),
        Some(value) if value.chars().any(char::is_control)
            || value.chars().count() > catalogue::FIELD_CHARS =>
        {
            return Err(format!("Enter one line of at most {} characters.", catalogue::FIELD_CHARS));
        }
        Some(value) => Some(value.to_owned()),
        None => fork.base().fields.get(&key).cloned(),
    };
    if fork.local().fields.get(&key) == value.as_ref() {
        return Err(format!("{name} is already at that value."));
    }
    let mut doc = held(fork)?;
    fork.edit(&mut doc, PART, LocalEdit::Field { name: name.into(), value })?;
    Ok(())
}

fn corrections(w: &mut World, section: NodeIdx, view: &Rc<Castle>, named: NodeIdx) {
    use super::super::studies::forms;
    let row = look::wrap_row(w, section);
    let name = forms::input(w, row, "Kept field", "", 190.);
    let local = forms::input(w, row, "Local value", "", 268.);
    for (label, restore) in [("Set kept field", false), ("Restore pinned field", true)] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (library, key) = match named_part(&look::field_text(w, named)) {
                Ok(pair) => pair,
                Err(why) => return v.say(w, format!("Nothing changed: {why}")),
            };
            let name = forms::text(w, name);
            let value = (!restore).then(|| forms::text(w, local));
            let edited = kept_fork(&shared, &library, &key).and_then(|(path, _, mut fork)| {
                correct_field(&mut fork, &name, value.as_deref())?;
                Ok(Edit::Source { path, bytes: fork.save()? })
            });
            match edited {
                Ok(edit) => apply_edit(
                    w, &v, &shared,
                    &format!("{label} · {library}/{key} · {}", name.trim()),
                    edit,
                ),
                Err(why) => v.say(w, format!("Refused, and the kept part is unchanged: {why}")),
            }
        });
    }
}

fn kept_fork(shared: &Shared, library: &str, key: &str) -> Result<(String, Vec<u8>, Fork), String> {
    let folder = format!("{}{library}/{key}/", kept::DIRECTORY);
    let fork_path = format!("{folder}{}", kept::FORK);
    let session = shared.session.borrow();
    if let Some(bytes) = session.bytes_of(&fork_path) {
        kept::pinned(&fork_path, bytes)?;
        let fork = Fork::reopen(bytes).map_err(|why| format!("{fork_path}: {why}"))?;
        return Ok((fork_path, bytes.to_vec(), fork));
    }
    let closure_path = format!("{folder}{}", kept::CLOSURE);
    let bytes = session.bytes_of(&closure_path).ok_or_else(|| {
        format!("the project keeps no {library}/{key}: inspect it and press Keep part first")
    })?;
    let fork = Fork::new(kept::pinned(&closure_path, bytes)?)?;
    Ok((fork_path, Vec::new(), fork))
}

fn background<T: Send + 'static>(
    w: &mut World,
    view: &Rc<Castle>,
    kind: Reading,
    work: impl FnOnce(&tokio::runtime::Runtime) -> Result<T, String> + Send + 'static,
    then: impl FnOnce(&mut World, &Rc<Castle>, &Rc<Shared>, Result<T, String>) + Send + 'static,
) {
    let Some(shared) = view.shared(w) else { return };
    let request = shared.work.library.parts.requests.begin(kind);
    let poster = w.poster();
    let item: ItemId = view.item;
    let started = std::thread::Builder::new()
        .name("lince-parts-library".into())
        .spawn(move || {
            let got = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())
                .and_then(|runtime| work(&runtime));
            poster.post(move |w: &mut World| {
                let Some(view) = view_of(w, item) else { return };
                let Some(shared) = view.shared(w) else { return };
                if shared.work.library.parts.requests.complete(kind, &request) {
                    then(w, &view, &shared, got);
                }
            });
        });
    if started.is_err() {
        view.say(w, "The parts library could not start a thread of its own; nothing changed.");
    }
}

pub(crate) fn folder_granted(w: &mut World, view: &Rc<Castle>, source: &str, name: &str) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project before opening a parts library.");
    };
    let parts = &shared.work.library.parts;
    let Some(file) = parts.asked.borrow_mut().take() else {
        return view.say(w, "Press Open parts library to name the library file first.");
    };
    let dir = match tempfile::tempdir() {
        Ok(dir) => Arc::new(dir),
        Err(e) => return view.say(w, format!("No local copy could be made: {e}")),
    };
    let generation = parts.generation.get().wrapping_add(1);
    parts.generation.set(generation);
    let making = Rc::new(Making {
        generation,
        source: source.to_owned(),
        folder: name.to_owned(),
        file,
        dir,
        tried: RefCell::default(),
    });
    *parts.making.borrow_mut() = Some(making.clone());
    view.say(
        w,
        format!(
            "Copying {} from {name} through its grant…",
            making.file
        ),
    );
    round(w, view, making);
}

fn current(shared: &Shared, generation: u64) -> Option<Rc<Making>> {
    shared
        .work
        .library
        .parts
        .making
        .borrow()
        .clone()
        .filter(|m| m.generation == generation)
}

fn abandon(w: &mut World, view: &Rc<Castle>, shared: &Shared, why: &str) {
    shared.work.library.parts.making.borrow_mut().take();
    view.say(
        w,
        format!("The parts library was not opened: {why}. The library opened before stays open."),
    );
}

fn round(w: &mut World, view: &Rc<Castle>, making: Rc<Making>) {
    let (dir, file, tried, generation) = (
        making.dir.clone(),
        making.file.clone(),
        making.tried.borrow().clone(),
        making.generation,
    );
    background(
        w,
        view,
        Reading::Open,
        move |runtime| runtime.block_on(mirror::wanted(dir.path(), &file, &tried)),
        move |w, view, shared, wanted| {
            let Some(making) = current(shared, generation) else {
                return;
            };
            let wanted = match wanted {
                Ok(wanted) => wanted,
                Err(why) => return abandon(w, view, shared, &why),
            };
            if wanted.is_empty() {
                return finish(w, view, making);
            }
            let remaining = Rc::new(Cell::new(wanted.len()));
            for rel in wanted {
                making.tried.borrow_mut().insert(rel.clone());
                let (making, remaining, view) = (making.clone(), remaining.clone(), view.clone());
                let place = format!("{}/{rel}", making.source);
                fetch_then(w, &place, move |w, got| {
                    let Some(shared) = view.shared(w) else { return };
                    if current(&shared, making.generation).is_none() {
                        return;
                    }
                    if let Ok(bytes) = got {
                        let path = making.dir.path().join(&rel);
                        let written = path
                            .parent()
                            .map_or(Ok(()), std::fs::create_dir_all)
                            .and_then(|()| std::fs::write(&path, &bytes[..]));
                        if let Err(e) = written {
                            return abandon(w, &view, &shared, &format!("{rel}: {e}"));
                        }
                    }
                    remaining.set(remaining.get() - 1);
                    if remaining.get() == 0 {
                        round(w, &view, making);
                    }
                });
            }
        },
    );
}

fn finish(w: &mut World, view: &Rc<Castle>, making: Rc<Making>) {
    let (dir, file, generation) = (making.dir.clone(), making.file.clone(), making.generation);
    background(
        w,
        view,
        Reading::Open,
        move |runtime| {
            runtime.block_on(async {
                let cat = mirror::open(dir.path(), &file).await?;
                let parts: u64 = cat.libraries.iter().map(|l| l.rows).sum();
                let unavailable: Vec<String> = cat
                    .libraries
                    .iter()
                    .flat_map(|l| l.unavailable.iter().map(move |u| format!("{}: {u}", l.name)))
                    .collect();
                let opened = (
                    cat.name.clone(),
                    cat.revision.clone(),
                    cat.libraries.len(),
                    parts,
                    unavailable,
                );
                cat.close().await?;
                Ok::<_, String>(opened)
            })
        },
        move |w, view, shared, opened| {
            let Some(making) = current(shared, generation) else {
                return;
            };
            let (name, revision, libraries, rows, unavailable) = match opened {
                Ok(opened) => opened,
                Err(why) => return abandon(w, view, shared, &why),
            };
            let copy = LibraryCopy {
                folder: making.folder.clone(),
                file: making.file.clone(),
                dir: making.dir.clone(),
                catalogue: name.clone(),
                revision,
            };
            let parts = &shared.work.library.parts;
            parts.making.borrow_mut().take();
            *parts.copy.borrow_mut() = Some(copy.clone());
            parts.found.borrow_mut().take();
            parts.inspected.borrow_mut().take();
            parts.review.borrow_mut().take();
            parts.requests.reset();
            showcases::opened(copy);
            shared.changed(w);
            view.say(
                w,
                format!(
                    "Opened {name} from {}: {libraries} libraries, {rows} parts, read from a local \
                     copy made through the grant.{}",
                    making.folder,
                    if unavailable.is_empty() {
                        String::new()
                    } else {
                        format!(" Fields not available: {}.", unavailable.join(", "))
                    }
                ),
            );
        },
    );
}

fn typed_end(label: &str, text: &str) -> Result<Option<(f64, String)>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let q =
        parse_quantity(text).map_err(|why| format!("{label}: {text} was not accepted · {why}"))?;
    Ok(Some((q.value, q.unit)))
}

fn range_end(
    label: &str,
    text: &str,
    name: &str,
    unit: catalogue::Unit,
) -> Result<Option<catalogue::Quantity>, String> {
    match typed_end(label, text) {
        Ok(None) => Ok(None),
        Ok(Some((value, typed))) if typed == unit.symbol() => {
            Ok(Some(catalogue::Quantity::new(value, unit)))
        }
        Ok(Some((_, typed))) => Err(format!(
            "{label}: {} is in {typed}, but {name} is in {}; a range is not converted",
            text.trim(),
            unit.symbol()
        )),
        Err(why) => Err(match catalogue::Quantity::parse(text, unit) {
            Ok(dialect) => format!(
                "{why} · the library's own values would read {} as {dialect}; a typed value \
                 states its unit",
                text.trim()
            ),
            Err(_) => why,
        }),
    }
}

fn range_line(from: &str, to: &str) -> String {
    let end = |label: &str, text: &str| match typed_end(label, text) {
        Ok(None) => format!("{label}: open"),
        Ok(Some((value, unit))) => format!("{label}: {} is {value} {unit}", text.trim()),
        Err(why) => why,
    };
    format!("{} · {}", end("Parameter from", from), end("Parameter to", to))
}

fn show_range(parts: &Parts, from: &str, to: &str) {
    let texts = (from.trim().to_owned(), to.trim().to_owned());
    *parts.range.borrow_mut() = Some((texts, range_line(from, to)));
}

fn query(cat: &catalogue::Catalogue, texts: &[String; 5]) -> Result<Query, String> {
    let [text, parameter, from, to, package] = texts;
    let given = |t: &String| Some(t.trim().to_owned()).filter(|t| !t.is_empty());
    let parameter = match given(parameter) {
        None => {
            if given(from).is_some() || given(to).is_some() {
                return Err("name the Catalogue parameter the range is for".into());
            }
            None
        }
        Some(name) => {
            let unit = cat
                .profile()
                .parameters
                .iter()
                .find(|p| p.field == name)
                .map(|p| p.unit)
                .ok_or_else(|| format!("the library types no parameter named {name}"))?;
            let min = range_end("Parameter from", from, &name, unit)?;
            let max = range_end("Parameter to", to, &name, unit)?;
            Some(Range { name, min, max })
        }
    };
    Ok(Query {
        text: given(text),
        parameter,
        footprint: given(package),
        ..Query::default()
    })
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let file = field(w, row, "Library file", "parts.kicad_dbl", 160.);
    {
        let v = view.clone();
        look::button(w, row, "Open parts library", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, file);
            if let Err(why) = mirror::Named::read(&typed) {
                return v.say(w, format!("No library was asked for: {why}"));
            }
            *shared.work.library.parts.asked.borrow_mut() = Some(typed.trim().to_owned());
            pick(w, v.item, Ask::PartsLibrary);
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Parts library", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let parts = &shared.work.library.parts;
            let making = parts.making.borrow().as_ref().map(|m| m.folder.clone());
            Arc::from(match (parts.copy.borrow().as_ref(), making) {
                (_, Some(folder)) => format!("copying {folder} through its grant"),
                (None, None) => "no parts library open · press Open parts library".to_owned(),
                (Some(copy), None) => format!(
                    "{} · a copy of {} ({}) · read-only · {}",
                    copy.catalogue,
                    copy.folder,
                    copy.file,
                    copy.revision.get(..19).unwrap_or(&copy.revision)
                ),
            })
        });
    }

    let row = look::wrap_row(w, section);
    let fields = [
        field(w, row, "Catalogue text", "", 110.),
        field(w, row, "Catalogue parameter", "", 110.),
        field(w, row, "Parameter from", "", 70.),
        field(w, row, "Parameter to", "", 70.),
        field(w, row, "Catalogue package", "", 110.),
    ];
    for end in [fields[2], fields[3]] {
        let v = view.clone();
        look::on_submit(w, end, move |w| {
            let Some(shared) = v.shared(w) else {
                return;
            };
            let [from, to] = [fields[2], fields[3]].map(|f| look::field_text(w, f));
            show_range(&shared.work.library.parts, &from, &to);
            shared.changed(w);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Search library", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(copy) = shared.work.library.parts.copy.borrow().clone() else {
                return v.say(w, "Open a parts library first.");
            };
            let texts = fields.map(|f| look::field_text(w, f));
            let ends = (texts[2].trim().to_owned(), texts[3].trim().to_owned());
            let parts = &shared.work.library.parts;
            let seen = parts.range.borrow().as_ref().map(|(shown, _)| shown) == Some(&ends);
            if !(ends.0.is_empty() && ends.1.is_empty()) && !seen {
                show_range(parts, &texts[2], &texts[3]);
                shared.changed(w);
                return v.say(
                    w,
                    "The typed range is shown under Parameter range; nothing was searched. Press \
                     Search library again to search with it.",
                );
            }
            background(
                w,
                &v,
                Reading::Search,
                move |runtime| {
                    runtime.block_on(async {
                        let mut cat = copy.open().await?;
                        let found = match query(&cat, &texts) {
                            Ok(q) => cat.search(&q).await,
                            Err(why) => Err(why),
                        };
                        cat.close().await?;
                        let page = found?;
                        let mut lines = vec![format!(
                            "{} of {} scanned{}",
                            page.matches,
                            page.scanned,
                            if page.truncated { ", more may match" } else { "" }
                        )];
                        for hit in &page.hits {
                            let e = &hit.entry;
                            lines.push(format!(
                                "{}/{} · {} / {} · revision {} · {}{}",
                                e.library,
                                e.key,
                                e.symbol,
                                e.footprint,
                                e.revision.as_deref().unwrap_or("not stated"),
                                match &hit.inspection.import {
                                    Ok(()) => "importable".to_owned(),
                                    Err(why) => format!("not importable: {why}"),
                                },
                                e.parameters
                                    .iter()
                                    .map(|p| format!(" · {} {}", p.name, p.nominal))
                                    .collect::<String>()
                            ));
                        }
                        Ok::<_, String>(lines)
                    })
                },
                |w, view, shared, found| {
                    let said = match &found {
                        Ok(lines) => format!("Search: {}.", lines[0]),
                        Err(why) => format!("Search refused: {why}"),
                    };
                    *shared.work.library.parts.found.borrow_mut() = Some(found);
                    shared.changed(w);
                    view.say(w, said);
                },
            );
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Parameter range", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match shared.work.library.parts.range.borrow().as_ref() {
                None => "no range typed · type each end with its unit, such as 4.7 kΩ".to_owned(),
                Some((_, line)) => line.clone(),
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Library hits", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match shared.work.library.parts.found.borrow().as_ref() {
                None => "no search yet".to_owned(),
                Some(Ok(lines)) => lines.join(" · "),
                Some(Err(why)) => format!("refused: {why}"),
            })
        });
    }

    let row = look::wrap_row(w, section);
    let named = field(w, row, "Library part", "", 160.);
    {
        let v = view.clone();
        look::button(w, row, "Inspect library part", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(copy) = shared.work.library.parts.copy.borrow().clone() else {
                return v.say(w, "Open a parts library first.");
            };
            let (library, key) = match named_part(&look::field_text(w, named)) {
                Ok(pair) => pair,
                Err(why) => return v.say(w, format!("Nothing inspected: {why}")),
            };
            background(
                w,
                &v,
                Reading::Inspect,
                move |runtime| {
                    runtime.block_on(async {
                        let mut cat = copy.open().await?;
                        let fetched = cat.fetch(&library, &key).await;
                        cat.close().await?;
                        let fetched = fetched?;
                        let mut lines = Vec::new();
                        showcases::describe(&mut lines, &fetched.entry, &fetched.inspection);
                        lines.push(match &fetched.part {
                            Ok(part) => format!("importable: {} terminals", part.terminals.len()),
                            Err(why) => format!("inspectable, not importable: {why}"),
                        });
                        Ok::<_, String>((lines, fetched.package()))
                    })
                },
                |w, view, shared, inspected| match inspected {
                    Ok((lines, package)) => {
                        let said = format!(
                            "Inspected {}/{}: {}",
                            package.entry.library,
                            package.entry.key,
                            lines.last().cloned().unwrap_or_default()
                        );
                        *shared.work.library.parts.inspected.borrow_mut() = Some((lines, package));
                        shared.changed(w);
                        view.say(w, said);
                    }
                    Err(why) => view.say(w, format!("Nothing inspected: {why}")),
                },
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Keep part", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some((_, package)) = shared.work.library.parts.inspected.borrow().clone() else {
                return v.say(w, "Inspect a library part first: only an inspected part is kept.");
            };
            if !matches_part(&look::field_text(w, named), &package) {
                return v.say(w, "Inspect the named Library part before keeping it.");
            }
            let (library, key) = (package.entry.library.clone(), package.entry.key.clone());
            let path = format!("{}{library}/{key}/{}", kept::DIRECTORY, kept::FORK);
            if let Err(why) = kept::place(&path) {
                return v.say(w, format!("Not kept: {why}"));
            }
            if kept_fork(&shared, &library, &key).is_ok() {
                return v.say(
                    w,
                    format!(
                        "Not kept: the project already keeps {library}/{key}. Open a newer release \
                         and press Review update to take its changes."
                    ),
                );
            }
            let library_edits = super::library_files(&shared).and_then(|files| {
                let footprint = package
                    .entry
                    .footprint
                    .split_once(':')
                    .map(|(_, name)| name.to_owned())
                    .unwrap_or_default();
                let held = shared
                    .session
                    .borrow()
                    .bytes_of(&format!(
                        "{}{}",
                        super::ELECTRONICS,
                        files.footprint_file(&footprint)
                    ))
                    .map(<[u8]>::to_vec);
                package.library_edits(&files, held.as_deref())
            });
            let library_edits = match library_edits {
                Ok(edits) => edits,
                Err(why) => return v.say(w, format!("Not kept: {why}")),
            };
            let files = package.files.len();
            let withheld = package.withheld.len();
            let bytes = match Fork::new(package).and_then(|fork| fork.save()) {
                Ok(bytes) => bytes,
                Err(why) => return v.say(w, format!("Not kept: {why}")),
            };
            apply_edit(
                w,
                &v,
                &shared,
                &format!(
                    "Keep part {library}/{key} as {}:{key} ({files} files packed, {withheld} \
                     withheld)",
                    lince_ecad::kicad::component::LIBRARY
                ),
                Edit::Batch(
                    std::iter::once(Edit::Source { path, bytes })
                        .chain(library_edits.into_iter().map(Edit::Sheet))
                        .collect(),
                ),
            );
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Library inspection", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(match shared.work.library.parts.inspected.borrow().as_ref() {
                None => "no part inspected".to_owned(),
                Some((lines, _)) => lines.join(" · "),
            })
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Kept parts", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(kept_parts(&shared))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Sheets to update from library", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(sheets_to_update(&shared))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Model gaps", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let gaps = crate::driver::parts::models::gaps(&shared.session.borrow());
            Arc::from(match gaps {
                Err(why) => format!("unavailable: {why}"),
                Ok(gaps) if gaps.is_empty() => "none".to_owned(),
                Ok(gaps) => gaps
                    .iter()
                    .map(crate::driver::parts::models::ModelGap::line)
                    .collect::<Vec<_>>()
                    .join(" · "),
            })
        });
    }

    let row = look::wrap_row(w, section);
    let pin = field(w, row, "Kept pin", "1", 50.);
    let model_pin = field(w, row, "Kept model pin", "", 60.);
    {
        let v = view.clone();
        look::button(w, row, "Map kept model pin", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (library, key) = match named_part(&look::field_text(w, named)) {
                Ok(pair) => pair,
                Err(why) => return v.say(w, format!("Nothing changed: {why}")),
            };
            let (pin, model) = (look::field_text(w, pin), look::field_text(w, model_pin));
            let model_pin = Some(model.trim().to_owned()).filter(|m| !m.is_empty());
            let edited = kept_fork(&shared, &library, &key).and_then(|(path, _, mut fork)| {
                let mut doc = held(&fork)?;
                fork.edit(
                    &mut doc,
                    PART,
                    LocalEdit::ModelPin {
                        pin: pin.trim().to_owned(),
                        model_pin: model_pin.clone(),
                    },
                )?;
                Ok((path, fork.save()?))
            });
            match edited {
                Ok((path, bytes)) => apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!(
                        "Map {library}/{key} pin {} to model pin {}",
                        pin.trim(),
                        model_pin.as_deref().unwrap_or("none")
                    ),
                    Edit::Source { path, bytes },
                ),
                Err(why) => v.say(w, format!("Refused, and the kept part is unchanged: {why}")),
            }
        });
    }

    corrections(w, section, view, named);

    let row = look::wrap_row(w, section);
    let review_field = field(w, row, "Review field", "", 160.);
    {
        let v = view.clone();
        look::button(w, row, "Review update", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (library, key) = match named_part(&look::field_text(w, named)) {
                Ok(pair) => pair,
                Err(why) => return v.say(w, format!("No review: {why}")),
            };
            let (path, bytes, fork) = match kept_fork(&shared, &library, &key) {
                Ok(found) => found,
                Err(why) => return v.say(w, format!("No review: {why}")),
            };
            let Some(copy) = shared.work.library.parts.copy.borrow().clone() else {
                return v.say(w, "Open the newer release of the library first.");
            };
            let catalogue = fork.pinned().catalogue.clone();
            if copy.catalogue != catalogue {
                return v.say(
                    w,
                    format!(
                        "No review: the open library is {}, and {library}/{key} was kept from \
                         {catalogue}. Open a release of {catalogue}.",
                        copy.catalogue
                    ),
                );
            }
            shared.work.library.parts.review.borrow_mut().take();
            shared.changed(w);
            background(
                w,
                &v,
                Reading::Review,
                move |runtime| {
                    runtime.block_on(async {
                        let mut cat = copy.open().await?;
                        let fetched = cat.fetch(&library, &key).await;
                        cat.close().await?;
                        Ok::<_, String>(fetched?.package())
                    })
                },
                move |w, view, shared, upstream| {
                    let reviewed = upstream.and_then(|upstream| {
                        let doc = held(&fork)?;
                        let review = fork.review(&upstream, &doc, PART)?;
                        Ok(Pending {
                            path,
                            bytes,
                            fork,
                            review,
                            doc,
                        })
                    });
                    match reviewed {
                        Ok(pending) => {
                            let open = pending.review.unresolved().count()
                                + usize::from(pending.review.needs_terminal_decision());
                            let said = format!(
                                "Reviewing {} against revision {}: {} field(s) differ, {open} \
                                 to decide. Nothing changes until Accept update.",
                                pending.fork.pin().source,
                                pending.review.upstream_revision,
                                pending.review.changes.len()
                            );
                            *shared.work.library.parts.review.borrow_mut() = Some(pending);
                            shared.changed(w);
                            view.say(w, said);
                        }
                        Err(why) => view.say(w, format!("No review: {why}")),
                    }
                },
            );
        });
    }
    for (label, choice) in [("Take upstream", Choice::Upstream), ("Keep local", Choice::Local)] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let target = look::field_text(w, named);
            let typed = look::field_text(w, review_field);
            let said = {
                let mut slot = shared.work.library.parts.review.borrow_mut();
                match slot.as_mut() {
                    None => "Press Review update first: no update is under review.".to_owned(),
                    Some(pending) if !matches_part(&target, pending.fork.pinned()) =>
                        "Return to the Library part under review before choosing a field.".to_owned(),
                    Some(pending) => {
                        let key = pending
                            .review
                            .changes
                            .iter()
                            .find(|c| c.key.describe() == typed.trim())
                            .map(|c| c.key.clone());
                        match key {
                            None => format!(
                                "No field {:?} differs in this review; name one as the review \
                                 lists it, such as pin 1 model pin.",
                                typed.trim()
                            ),
                            Some(key) => match pending.review.choose(&key, choice) {
                                Ok(()) => pending
                                    .review
                                    .change(&key)
                                    .map(|c| c.describe())
                                    .unwrap_or_default(),
                                Err(why) => format!("Refused: {why}"),
                            },
                        }
                    }
                }
            };
            shared.changed(w);
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Use distinct terminals", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let target = look::field_text(w, named);
            let said = {
                let mut slot = shared.work.library.parts.review.borrow_mut();
                match slot.as_mut() {
                    None => "Press Review update first.",
                    Some(pending) if !matches_part(&target, pending.fork.pinned()) =>
                        "Return to the Library part under review before deciding.",
                    Some(pending) => {
                        if pending.review.confirm_distinct_terminals() {
                            "Added pins will be new terminals. No connection follows a removed pin."
                        } else {
                            "No pin replacement needs a decision."
                        }
                    }
                }
            };
            shared.changed(w);
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Discard update", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let parts = &shared.work.library.parts;
            parts.requests.cancel(Reading::Review);
            parts.review.borrow_mut().take();
            shared.changed(w);
            v.say(w, "Discarded the review. The kept part is unchanged.");
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Accept update", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let target = look::field_text(w, named);
            let accepted = {
                let mut slot = shared.work.library.parts.review.borrow_mut();
                let Some(pending) = slot.as_mut() else {
                    return v.say(w, "Press Review update first: no update is under review.");
                };
                if !matches_part(&target, pending.fork.pinned()) {
                    return v.say(w, "Return to the Library part under review before accepting it.");
                }
                let now = shared
                    .session
                    .borrow()
                    .bytes_of(&pending.path)
                    .map(<[u8]>::to_vec)
                    .unwrap_or_default();
                if now != pending.bytes {
                    Err("the kept part changed since this review; press Review update again"
                        .to_owned())
                } else {
                    let mut fork = pending.fork.clone();
                    let mut doc = pending.doc.clone();
                    fork.accept(pending.review.clone(), &mut doc)
                        .map_err(|why| format!("not accepted: {why}"))
                        .and_then(|_| {
                            let library =
                                library_update(&shared, pending.fork.pinned(), fork.pinned())?;
                            Ok((fork.save()?, library))
                        })
                        .map(|(bytes, library)| (pending.path.clone(), bytes, fork.pin(), library))
                }
            };
            let (path, bytes, pin, library) = match accepted {
                Ok(found) => found,
                Err(why) => return v.say(w, format!("Refused, and the kept part is unchanged: {why}")),
            };
            apply_edit(
                w,
                &v,
                &shared,
                &format!("Accept update of {} to revision {}", pin.source, pin.revision),
                Edit::Batch(
                    std::iter::once(Edit::Source {
                        path: path.clone(),
                        bytes: bytes.clone(),
                    })
                    .chain(library.into_iter().map(Edit::Sheet))
                    .collect(),
                ),
            );
            if shared.session.borrow().bytes_of(&path) == Some(bytes.as_slice()) {
                shared.work.library.parts.review.borrow_mut().take();
                shared.changed(w);
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Update review", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let slot = shared.work.library.parts.review.borrow();
            let Some(pending) = slot.as_ref() else {
                return Arc::from("no update under review");
            };
            let review = &pending.review;
            let mut lines = vec![format!(
                "{}: revision {} → {}",
                pending.fork.pin().source,
                pending.fork.pin().revision,
                review.upstream_revision
            )];
            lines.extend(review.changes.iter().map(|c| c.describe()));
            lines.extend(review.renamed.iter().map(|r| format!("renamed: {r}")));
            lines.extend(review.added.iter().map(|a| format!("added: {a}")));
            lines.extend(review.removed.iter().map(|r| format!("removed: {r}")));
            lines.extend(review.notices.iter().map(|n| format!("notice: {n}")));
            if !review.added.is_empty() && !review.removed.is_empty()
                && !review.needs_terminal_decision()
            {
                lines.push("Confirmed separate terminal identities for added pins".into());
            }
            lines.extend(review.problems().into_iter().map(|p| format!("problem: {p}")));
            lines.push(affected_text(&shared, &pending.path, pending.fork.pinned()));
            Arc::from(lines.join(" · "))
        });
    }
}

fn affected_text(shared: &Shared, path: &str, pinned: &Package) -> String {
    let session = shared.session.borrow();
    let symbol = format!("Ailuros:{}", pinned.entry.key);
    let mut placements: Vec<String> = Vec::new();
    for (member, staged) in session.sources() {
        if !(member.starts_with(super::ELECTRONICS) && member.ends_with(".kicad_sch")) {
            continue;
        }
        let Ok(sheet) = lince_ecad::kicad::sheet::SheetFile::parse(member, &staged.bytes) else {
            continue;
        };
        placements.extend(
            sheet
                .symbols()
                .iter()
                .filter(|s| s.lib_id == symbol)
                .map(|s| s.reference.clone()),
        );
    }
    placements.sort();
    placements.dedup();
    let mut paths = vec![path.to_owned()];
    if let Ok(files) = super::library_files(shared) {
        paths.push(format!("{}{}", super::ELECTRONICS, files.symbols));
        if let Some((_, footprint)) = pinned.entry.footprint.split_once(':') {
            paths.push(format!(
                "{}{}",
                super::ELECTRONICS,
                files.footprint_file(footprint)
            ));
        }
    }
    let verdicts: Vec<String> = session
        .affected_by(&paths)
        .iter()
        .map(|target| target.label())
        .collect();
    format!(
        "adopting reaches placement(s) {} and verdict(s) {}",
        if placements.is_empty() {
            "none".to_owned()
        } else {
            placements.join(", ")
        },
        if verdicts.is_empty() {
            "none".to_owned()
        } else {
            verdicts.join(", ")
        }
    )
}

fn library_update(
    shared: &Shared,
    old: &Package,
    newer: &Package,
) -> Result<Vec<lince_ecad::kicad::edit::Edit>, String> {
    let files = super::library_files(shared)?;
    let name = |p: &Package| {
        p.entry
            .footprint
            .split_once(':')
            .map(|(_, name)| name.to_owned())
            .unwrap_or_default()
    };
    let (before, after) = (name(old), name(newer));
    let held = shared
        .session
        .borrow()
        .bytes_of(&format!(
            "{}{}",
            super::ELECTRONICS,
            files.footprint_file(&after)
        ))
        .map(<[u8]>::to_vec);
    let edits = old.library_update(newer, &files, held.as_deref())?;
    let replaces_footprint = edits.iter().any(|e| {
        matches!(
            e.change,
            lince_ecad::kicad::edit::Change::ReplaceLibraryFootprint { .. }
        )
    });
    if replaces_footprint {
        let others: Vec<String> = kept_packages(shared)
            .into_iter()
            .filter(|p| {
                (p.entry.library.as_str(), p.entry.key.as_str())
                    != (old.entry.library.as_str(), old.entry.key.as_str())
                    && name(p) == before
            })
            .map(|p| format!("{}/{}", p.entry.library, p.entry.key))
            .collect();
        if !others.is_empty() {
            return Err(format!(
                "footprint {before} changed upstream, and {} also use it; replacing it would \
                 change them too",
                others.join(", ")
            ));
        }
    }
    Ok(edits)
}

fn kept_packages(shared: &Shared) -> Vec<Package> {
    let session = shared.session.borrow();
    let mut folders: BTreeMap<String, String> = BTreeMap::new();
    for path in session.sources().keys() {
        let Ok(at) = kept::place(path) else { continue };
        match at.member {
            kept::Member::Fork => {
                folders.insert(at.folder(), path.clone());
            }
            kept::Member::Closure => {
                folders.entry(at.folder()).or_insert_with(|| path.clone());
            }
            kept::Member::Model | kept::Member::Spice => {}
        }
    }
    folders
        .into_values()
        .filter_map(|path| kept::pinned(&path, session.bytes_of(&path)?).ok())
        .collect()
}

fn sheets_to_update(shared: &Shared) -> String {
    let lib_ids: Vec<String> = kept_packages(shared)
        .iter()
        .map(|p| format!("{}:{}", lince_ecad::kicad::component::LIBRARY, p.entry.key))
        .collect();
    let files = super::super::circuit::kicad_files(&shared.session.borrow());
    let pending = lince_ecad::kicad::edit::differing_definitions(&files, &lib_ids);
    if pending.is_empty() {
        "none".to_owned()
    } else {
        pending
            .iter()
            .map(|(sheet, lib_id)| format!("{sheet}: {lib_id} · update from library pending"))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

fn kept_parts(shared: &Shared) -> String {
    let session = shared.session.borrow();
    let mut folders: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
    for path in session.sources().keys() {
        let Ok(at) = kept::place(path) else { continue };
        let slot = folders.entry(at.folder()).or_default();
        match at.member {
            kept::Member::Fork => slot.0 = Some(path.clone()),
            kept::Member::Closure => slot.1 = Some(path.clone()),
            kept::Member::Model | kept::Member::Spice => {}
        }
    }
    let lines: Vec<String> = folders
        .into_values()
        .filter_map(|(fork, closure)| {
            let path = fork.or(closure)?;
            let bytes = session.bytes_of(&path)?;
            Some(match kept::pinned(&path, bytes) {
                Err(why) => why,
                Ok(package) => {
                    let local = Fork::reopen(bytes)
                        .map(|f| f.local_changes())
                        .unwrap_or_default();
                    format!(
                        "{}/{} revision {} · {} · {} files packed · local changes: {}",
                        package.entry.library,
                        package.entry.key,
                        package.entry.revision.as_deref().unwrap_or("not stated"),
                        match package.part() {
                            Ok(part) => format!("{} terminals", part.terminals.len()),
                            Err(why) => format!("does not import: {why}"),
                        },
                        package.files.len(),
                        if local.is_empty() {
                            "none".to_owned()
                        } else {
                            local.join(", ")
                        }
                    )
                }
            })
        })
        .collect();
    if lines.is_empty() {
        "no part kept".to_owned()
    } else {
        lines.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_measurement_survives_model_conflict_and_never_alters_the_pinned_part() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let fetch = |newer| {
            let copy = crate::driver::parts::samples::copy(newer).unwrap();
            runtime.block_on(async {
                let mut cat = copy.open().await.unwrap();
                let fetched = cat.fetch("Diodes", "LED-RED-0603").await.unwrap();
                cat.close().await.unwrap();
                fetched.package()
            })
        };
        let mut fork = Fork::new(fetch(false)).unwrap();
        let initial = fork.pin();
        assert!(matches_part("Diodes/LED-RED-0603", fork.pinned()));
        assert!(!matches_part("Resistors/R-10K-0805", fork.pinned()));
        let name = "Measured spread";
        let key = catalogue::Key::Field(name.into());
        let note = "+/-2% measured on unit D7";
        let before = fork.save().unwrap();
        for (field, value) in [("", Some(note)), (name, Some("  ")), (name, None)] {
            assert!(correct_field(&mut fork, field, value).is_err());
            assert_eq!(fork.save().unwrap(), before);
        }
        correct_field(&mut fork, name, Some(note)).unwrap();
        assert_eq!(fork.pin(), initial);
        assert!(!fork.base().fields.contains_key(&key));
        assert_eq!(fork.local().fields[&key], note);
        let mut doc = held(&fork).unwrap();
        fork.edit(&mut doc, PART, LocalEdit::ModelPin {
            pin: "1".into(),
            model_pin: Some("K".into()),
        }).unwrap();
        let mut review = fork.review(&fetch(true), &doc, PART).unwrap();
        let unresolved = review.unresolved().map(|c| c.key.clone()).collect::<Vec<_>>();
        assert_eq!(unresolved.len(), 1);
        assert_eq!(unresolved[0].describe(), "pin 1 model pin");
        let prior = fork.save().unwrap();
        assert!(fork.accept(review.clone(), &mut doc).is_err());
        assert_eq!(fork.save().unwrap(), prior);
        review.choose(&unresolved[0], Choice::Upstream).unwrap();
        fork.accept(review, &mut doc).unwrap();
        let mut reopened = Fork::reopen(&fork.save().unwrap()).unwrap();
        assert_eq!(reopened.pin().revision, "2");
        assert_eq!(reopened.local().fields[&key], note);
        assert!(!reopened.base().fields.contains_key(&key));
        correct_field(&mut reopened, name, None).unwrap();
        assert!(!reopened.local().fields.contains_key(&key));
        assert_eq!(reopened.pin(), fork.pin());
    }

    #[test]
    fn late_catalogue_replies_never_replace_a_newer_review_or_cross_a_project() {
        let first = Requests::default();
        let other = Requests::default();
        let old = first.begin(Reading::Review);
        let search = first.begin(Reading::Search);
        let new = first.begin(Reading::Review);
        let foreign = other.begin(Reading::Review);
        assert!(!other.complete(Reading::Review, &new));
        assert!(!first.complete(Reading::Review, &old));
        assert!(first.complete(Reading::Search, &search));
        assert!(first.complete(Reading::Review, &new));
        assert!(!first.complete(Reading::Review, &new));
        assert!(other.complete(Reading::Review, &foreign));
        let discarded = first.begin(Reading::Review);
        first.cancel(Reading::Review);
        assert!(!first.complete(Reading::Review, &discarded));
        let previous = first.begin(Reading::Inspect);
        first.reset();
        assert!(!first.complete(Reading::Inspect, &previous));
    }

    #[test]
    fn a_range_end_states_its_unit_and_is_shown_before_it_is_searched_with() {
        assert_eq!(
            range_line("4 kΩ", " 20 kΩ "),
            "Parameter from: 4 kΩ is 4000 Ω · Parameter to: 20 kΩ is 20000 Ω"
        );
        assert_eq!(range_line("1 V", ""), "Parameter from: 1 V is 1 V · Parameter to: open");
        let ohm = catalogue::Unit::Ohm;
        assert_eq!(
            range_end("Parameter from", "4.7 kΩ", "Resistance", ohm),
            Ok(Some(catalogue::Quantity::new(4700.0, ohm)))
        );
        assert_eq!(range_end("Parameter to", " ", "Resistance", ohm), Ok(None));
        assert_eq!(
            range_end("Parameter from", "1 V", "Resistance", ohm),
            Err(
                "Parameter from: 1 V is in V, but Resistance is in Ω; a range is not converted"
                    .to_owned()
            )
        );
        let bare = range_end("Parameter from", "4k", "Resistance", ohm).expect_err("no unit");
        assert!(bare.starts_with("Parameter from: 4k was not accepted · "), "{bare}");
        assert!(bare.contains("explicit unit"), "{bare}");
        assert!(
            bare.ends_with("the library's own values would read 4k as 4 kΩ; a typed value states \
                 its unit"),
            "{bare}"
        );
        let dialect = catalogue::Quantity::parse("4k7", ohm).expect("the dialect reads 4k7");
        assert!((dialect.value - 4700.0).abs() < 1e-9, "{}", dialect.value);
    }

    #[test]
    fn a_part_is_named_as_library_and_key() {
        assert_eq!(
            named_part(" Diodes / LED-RED-0603 ").unwrap(),
            ("Diodes".to_owned(), "LED-RED-0603".to_owned())
        );
        assert!(named_part("LED-RED-0603").is_err());
        assert!(named_part("/LED").is_err());
    }

    #[test]
    fn a_kept_led_is_reviewed_against_its_newer_release_and_accepted_offline() {
        let older = crate::driver::parts::samples::copy(false).unwrap();
        let newer = crate::driver::parts::samples::copy(true).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let fetch = |copy: &LibraryCopy| {
            runtime.block_on(async {
                let mut cat = copy.open().await.unwrap();
                let fetched = cat.fetch("Diodes", "LED-RED-0603").await.unwrap();
                cat.close().await.unwrap();
                fetched.package()
            })
        };
        let pinned = fetch(&older);
        let upstream = fetch(&newer);
        drop(older);
        let mut fork = Fork::reopen(&Fork::new(pinned).unwrap().save().unwrap()).unwrap();
        let mut doc = held(&fork).unwrap();
        fork.edit(
            &mut doc,
            PART,
            LocalEdit::ModelPin {
                pin: "1".into(),
                model_pin: Some("K".into()),
            },
        )
        .unwrap();
        let fork = Fork::reopen(&fork.save().unwrap()).unwrap();
        let doc = held(&fork).unwrap();
        let mut review = fork.review(&upstream, &doc, PART).unwrap();
        let conflict = review
            .changes
            .iter()
            .find(|c| c.key.describe() == "pin 1 model pin")
            .unwrap()
            .clone();
        assert_eq!(
            conflict.describe(),
            "pin 1 model pin: pinned none · upstream A · local K · conflict: choose upstream or local"
        );
        let mut doc = held(&fork).unwrap();
        assert!(fork.clone().accept(review.clone(), &mut doc).is_err());
        review.choose(&conflict.key, Choice::Upstream).unwrap();
        let mut accepted = fork.clone();
        let mut doc = held(&fork).unwrap();
        accepted.accept(review, &mut doc).unwrap();
        assert_eq!(accepted.pin().revision, "2");
        assert_eq!(Fork::reopen(&accepted.save().unwrap()).unwrap().pin().revision, "2");
    }

    #[test]
    fn an_accepted_update_lands_in_the_project_library_and_undo_restores_it() {
        use lince_ailuros_project::session::{Seed, Session};
        use lince_ecad::kicad::component::LibraryFiles;
        use lince_ecad::kicad::edit::{Change, Edit as Kicad, Target, differing_definitions};
        use lince_ecad::kicad::symbol::SymbolLibrary;

        let fetch = |copy: LibraryCopy| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let mut cat = copy.open().await.unwrap();
                let fetched = cat.fetch("Diodes", "LED-RED-0603").await.unwrap();
                cat.close().await.unwrap();
                fetched.package()
            })
        };
        let pinned = fetch(crate::driver::parts::samples::copy(false).unwrap());
        let upstream = fetch(crate::driver::parts::samples::copy(true).unwrap());

        let (mut session, _) = Session::new_project("KeptLed", Seed::Sheet).unwrap();
        let run = |session: &mut Session, edit: Edit| {
            let preview = session.preview(&edit).unwrap();
            session.apply(preview).unwrap();
        };
        let files = |session: &Session| {
            LibraryFiles::resolve(
                session.bytes_of("electronics/sym-lib-table"),
                session.bytes_of("electronics/fp-lib-table"),
            )
            .unwrap()
        };
        let library = files(&session);
        let symbols = format!("electronics/{}", library.symbols);
        let pins = |session: &Session| -> Vec<String> {
            let bytes = session.bytes_of(&symbols).unwrap();
            let library = SymbolLibrary::parse("Ailuros.kicad_sym", bytes).unwrap();
            let mut names: Vec<String> = library
                .symbol("LED-RED-0603")
                .unwrap()
                .pins
                .iter()
                .map(|p| format!("{} {}", p.number, p.name))
                .collect();
            names.sort();
            names
        };
        let fork_path = format!("{}Diodes/LED-RED-0603/{}", kept::DIRECTORY, kept::FORK);

        let keep = pinned.library_edits(&library, None).unwrap();
        run(
            &mut session,
            Edit::Batch(
                std::iter::once(Edit::Source {
                    path: fork_path.clone(),
                    bytes: Fork::new(pinned.clone()).unwrap().save().unwrap(),
                })
                .chain(keep.into_iter().map(Edit::Sheet))
                .collect(),
            ),
        );
        let sheet = session
            .sources()
            .keys()
            .find_map(|p| p.strip_prefix("electronics/").filter(|n| n.ends_with(".kicad_sch")))
            .unwrap()
            .to_owned();
        run(
            &mut session,
            Edit::Sheet(Kicad {
                file: sheet.clone(),
                target: Target::Root,
                change: Change::AddSymbol {
                    lib_id: "Ailuros:LED-RED-0603".into(),
                    footprint: None,
                    reference: "D1".into(),
                    value: "Red".into(),
                    at: [50_800_000, 50_800_000],
                    rotation_mdeg: 0,
                    unit: 1,
                    uuid: "77777777-0000-4000-8000-000000000001".into(),
                },
            }),
        );
        assert_eq!(pins(&session), ["1 K", "2 A"]);
        let lib_ids = ["Ailuros:LED-RED-0603".to_owned()];
        let pending =
            |session: &Session| differing_definitions(&circuit_files(session), &lib_ids);
        assert!(pending(&session).is_empty());

        let fork = Fork::reopen(session.bytes_of(&fork_path).unwrap()).unwrap();
        let doc = held(&fork).unwrap();
        let review = fork.review(&upstream, &doc, PART).unwrap();
        assert_eq!(review.unresolved().count(), 0, "nothing local is in the way");
        let mut accepted = fork.clone();
        let mut doc = held(&fork).unwrap();
        accepted.accept(review, &mut doc).unwrap();
        let update = fork
            .pinned()
            .library_update(accepted.pinned(), &files(&session), None)
            .unwrap();
        assert!(update.iter().all(|e| !matches!(
            e.change,
            Change::ReplaceLibraryFootprint { .. } | Change::AddLibraryFootprint { .. }
        )));
        run(
            &mut session,
            Edit::Batch(
                std::iter::once(Edit::Source {
                    path: fork_path.clone(),
                    bytes: accepted.save().unwrap(),
                })
                .chain(update.into_iter().map(Edit::Sheet))
                .collect(),
            ),
        );
        assert_eq!(pins(&session), ["1 CATHODE", "2 ANODE"]);
        assert_eq!(
            pending(&session),
            [(sheet.clone(), "Ailuros:LED-RED-0603".to_owned())],
            "the sheet keeps its copy until it is updated from the library"
        );

        let again = fork
            .pinned()
            .library_update(accepted.pinned(), &files(&session), None)
            .unwrap();
        assert!(session.preview(&Edit::Batch(again.into_iter().map(Edit::Sheet).collect())).is_err());

        session.undo().unwrap();
        assert_eq!(pins(&session), ["1 K", "2 A"]);
        assert_eq!(
            Fork::reopen(session.bytes_of(&fork_path).unwrap()).unwrap().pin().revision,
            "1"
        );
        assert!(pending(&session).is_empty());
    }

    fn circuit_files(session: &lince_ailuros_project::session::Session) -> BTreeMap<String, Vec<u8>> {
        super::super::super::circuit::kicad_files(session)
    }
}
