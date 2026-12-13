//! The Showoff's parts board in two presentations on the one store (stage 009; the workspace
//! components' `scene::presentations`): the Program's part.
//!
//! "Open the parts board" starts a new store in the Program's data directory holding
//! `lince_scene::doc::grid(4, 4)`: four parts half a metre apart. It is presented on a surface
//! anchored to Part 1 in the model (sized in metres); "Pin the HUD" adds a second presentation of
//! the same content, pinned to the view's top right (sized in logical pixels at the output's
//! scale). Each presentation has its own anchor, layout and focus; one owns typed input
//! (`lince_world::presentation`). A typed x is one edit of the part the input owner selected,
//! accepted by the store through the same path as every other edit.
//!
//! Every presentation reads the store's accepted revision: the readout of that revision is one
//! draw product leased by each open presentation, made by the first and reused by the others. A
//! frame runs after each action, then frames until nothing waits for its fence, so what no
//! presentation leases any more is released once its last frame completed. Closing a
//! presentation releases its leases only; the store is never written by a presentation. What the
//! presentations chose (which are open, their focus, the input owner) is kept in a small file
//! beside the store, never in the model, and found again when the board is reopened (03.T07).
//!
//! "Open a second view of 10,000 occurrences" runs `SharedScene`: the GPU instance memory of a
//! population, counted as the Stage allocates it, with one view and then two.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lince_journal::model::{Edit, ModelStore, Receipt};
use lince_scene::doc::{self, Coordinate, DocOp, Document};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_workspace::scene::presentations::{self as view, Which};
use lince_world::math::DVec3;
use lince_world::presentation::{
    self as present, Anchor, Corner, Layout, Presentation, PresentationId, Presentations,
    SharedScene,
};
use lince_world::scale::unit::trim;

use super::behavior::decimal;

/// Parts on the board, each its own definition.
const PARTS: usize = 4;
/// Occurrences of the population.
const POPULATION: usize = 10_000;

/// What a session keeps of the parts board.
#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    /// Keep the last submitted move for comparison with the reopened board's own log.
    last_move: Option<(Edit, Receipt)>,
    presentations: Option<Presentations>,
    surface: Option<PresentationId>,
    hud: Option<PresentationId>,
    /// The population's lines, once run.
    population: Vec<String>,
    pictures: Vec<Arc<lince_content::media::ScaleView>>,
    camera_count: usize,
    /// Why the board could not be opened.
    note: Option<String>,
}

/// The first placement of a definition named `name`, in key order.
fn named(doc: &Document, name: &str) -> Option<SlotId> {
    doc.placements
        .iter()
        .find(|(_, p)| {
            doc.definitions
                .get(&p.definition)
                .is_some_and(|d| &*d.name == name)
        })
        .map(|(slot, _)| *slot)
}

/// A placement's name: its definition's.
fn name(doc: &Document, slot: SlotId) -> String {
    doc.placements
        .get(&slot)
        .and_then(|p| doc.definitions.get(&p.definition))
        .map(|d| d.name.to_string())
        .unwrap_or_else(|| slot.to_string())
}

/// The surface: on Part 1 of the model, 0.75 × 0.5 m, 48 characters a line.
fn surface_place(doc: &Document) -> Option<(Anchor, Layout)> {
    let frame = named(doc, "Part 1")?;
    Some((
        Anchor::Model {
            frame,
            at: [0.0, 0.25, 0.0],
        },
        Layout {
            size: [0.75, 0.5],
            advance: 1.0 / 64.0,
            line: 1.0 / 32.0,
            scale: 1.0,
        },
    ))
}

/// The HUD: 24 px in from the view's top right, 320 × 160 logical px at scale 2.
fn hud_place() -> (Anchor, Layout) {
    (
        Anchor::Screen {
            corner: Corner::TopRight,
            offset: [24.0, 24.0],
        },
        Layout {
            size: [320.0, 160.0],
            advance: 8.0,
            line: 20.0,
            scale: 2.0,
        },
    )
}

fn id(s: &State, which: Which) -> Option<PresentationId> {
    match which {
        Which::Surface => s.surface,
        Which::Hud => s.hud,
    }
}

fn set_id(s: &mut State, which: Which, to: Option<PresentationId>) {
    match which {
        Which::Surface => s.surface = to,
        Which::Hud => s.hud = to,
    }
}

fn which_of(s: &State, presentation: PresentationId) -> Option<Which> {
    Which::ALL
        .into_iter()
        .find(|w| id(s, *w) == Some(presentation))
}

/// One frame at the store's revision, then frames until nothing waits for its fence.
fn tick(s: &mut State) {
    let (Some(store), Some(p)) = (s.store.as_ref(), s.presentations.as_mut()) else {
        return;
    };
    let doc = store.document();
    let revision = store.seen();
    let read = || present::readout(doc);
    p.frame(revision, &read);
    p.settle(revision, &read);
}

/// Opens presentation `which` where it belongs.
fn present_which(s: &mut State, which: Which) -> Result<(), String> {
    if id(s, which).is_some() {
        return Err(view::ALREADY_OPEN.into());
    }
    let store = s.store.as_ref().ok_or(view::NO_BOARD)?;
    let (anchor, layout) = match which {
        Which::Surface => surface_place(store.document()).ok_or(view::NO_OCCURRENCE)?,
        Which::Hud => hud_place(),
    };
    let p = s.presentations.as_mut().ok_or(view::NO_BOARD)?;
    let opened = p.open(which.name(), anchor, layout);
    set_id(s, which, Some(opened));
    Ok(())
}

/// What the presentations chose, kept beside the store: `<store>.presentations`.
fn presentations_file(dir: &Path) -> PathBuf {
    dir.with_extension("presentations")
}

fn key(which: Which) -> &'static str {
    match which {
        Which::Surface => "surface",
        Which::Hud => "hud",
    }
}

/// Writes which presentations are open, their focus and the input owner beside the store (view
/// state, not the content).
fn save(s: &State, dir: &Path) -> Result<(), String> {
    let Some(p) = &s.presentations else {
        return Ok(());
    };
    let mut text = String::new();
    for which in Which::ALL {
        let open = id(s, which).and_then(|i| p.get(i));
        let focus = open
            .and_then(|q| q.focus)
            .map_or_else(|| "-".to_string(), |slot| slot.to_string());
        let state = if open.is_some() { "open" } else { "closed" };
        text.push_str(&format!("{} {state} {focus}\n", key(which)));
    }
    let input = p.input().and_then(|i| which_of(s, i)).map_or("-", key);
    text.push_str(&format!("input {input}\n"));
    std::fs::write(presentations_file(dir), text).map_err(|e| e.to_string())
}

/// What the presentations chose, read back and resolved in `doc`: the open ones with their
/// focus, and the input owner. Without the file, the surface alone.
fn load(dir: &Path, doc: &Document) -> (Vec<(Which, Option<SlotId>)>, Option<Which>) {
    let Ok(text) = std::fs::read_to_string(presentations_file(dir)) else {
        return (vec![(Which::Surface, None)], None);
    };
    let which = |word: &str| Which::ALL.into_iter().find(|w| key(*w) == word);
    let mut open = Vec::new();
    let mut input = None;
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["input", owner] => input = which(*owner),
            [k, "open", focus] => {
                if let Some(w) = which(*k) {
                    let slot = doc
                        .placements
                        .keys()
                        .find(|slot| slot.to_string() == *focus)
                        .copied();
                    open.push((w, slot));
                }
            }
            _ => {}
        }
    }
    (open, input)
}

fn verify_move(store: &ModelStore, edit: &Edit, receipt: &Receipt) -> Result<(), String> {
    let [DocOp::Move { slot, to, .. }] = edit.ops.as_slice() else {
        return Err("Expected a single placement move.".into());
    };
    if receipt.digest != edit.digest()
        || receipt.seq != store.seen()
        || receipt.revision != store.revision()
        || store.receipt(&edit.request) != Some(receipt)
        || store.document().placements.get(slot).map(|p| &p.pose) != Some(to)
    {
        return Err("The placement and its receipt do not match the board revision.".into());
    }
    Ok(())
}

/// Accepts `ops` as one edit.
fn accept(s: &mut State, ops: Vec<DocOp>) -> Result<(), String> {
    let store = s.store.as_mut().ok_or(view::NO_BOARD)?;
    let edit = Edit {
        request: Text::from(nucleus::new_uid("request")),
        actor: None,
        ops,
    };
    let accepted = store.accept(&edit).map_err(|e| e.to_string())?;
    verify_move(store, &edit, &accepted.receipt)?;
    s.last_move = Some((edit, accepted.receipt));
    if store.snapshot_due() {
        store.snapshot().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A population of 10,000 occurrences in one view, then two: what each draws and the GPU
/// instance memory, counted as the Stage allocates it.
fn population() -> (Vec<String>, Vec<Arc<lince_content::media::ScaleView>>) {
    let mut scene = SharedScene::of(&doc::grid(POPULATION, 1));
    let n = present::grouped(scene.occurrences() as u64);
    let camera = scene.camera(DVec3::new(0.0, -1.0, 0.8));
    scene.open_view(camera);
    let one = scene.frame();
    let (bytes1, allocations1) = (scene.memory.bytes(), scene.memory.allocations);
    let camera = scene.camera(DVec3::new(0.15, 0.1, 0.08));
    scene.open_view(camera);
    let two = scene.frame();
    let (bytes2, allocations2) = (scene.memory.bytes(), scene.memory.allocations);
    let drawn = |v: &[present::ViewDrawn], k: usize| v.get(k).map_or(0, |d| u64::from(d.drawn));
    let mut lines = vec![format!(
        "One view of {n} occurrences draws {} of them; GPU instance memory {} bytes in {allocations1} allocations.",
        present::grouped(drawn(one.as_slice(), 0)),
        present::grouped(bytes1),
    )];
    lines.push(if (bytes2, allocations2) == (bytes1, allocations1) {
        format!(
            "Two views of {n} occurrences: GPU instance memory unchanged, {} bytes in {allocations2} allocations; the second view draws {} from its own list.",
            present::grouped(bytes2),
            present::grouped(drawn(two.as_slice(), 1)),
        )
    } else {
        format!(
            "Two views of {n} occurrences: GPU instance memory grew from {} to {} bytes.",
            present::grouped(bytes1),
            present::grouped(bytes2),
        )
    });
    lines.push(format!(
        "Copies per view of the instances would add {} bytes for the second view.",
        present::grouped(scene.copies_bytes(2).saturating_sub(scene.copies_bytes(1)))
    ));
    for i in 2..8 {
        let angle = i as f64 * std::f64::consts::FRAC_PI_4;
        scene.open_view(scene.camera(DVec3::new(angle.cos(), angle.sin(), 1.1)));
    }
    let eight = scene.frame();
    lines.push(format!(
        "Eight views draw {} rows across {} cameras. Shared rows use {} bytes in {} allocations.",
        present::grouped(eight.iter().map(|d| d.drawn as u64).sum()),
        eight.len(),
        present::grouped(scene.memory.bytes()),
        scene.memory.allocations,
    ));
    (lines, scene.stage_views())
}

/// A new store of the board in `dir`, in place of the one there, presented on the surface.
fn open_example(s: &mut State, dir: &Path) -> Result<String, String> {
    // The store there is closed first: it holds the folder's lock.
    let population = std::mem::take(&mut s.population);
    *s = State {
        population,
        camera_count: s.camera_count,
        pictures: std::mem::take(&mut s.pictures),
        ..State::default()
    };
    let opened = (|| {
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let file = presentations_file(dir);
        if file.exists() {
            std::fs::remove_file(&file).map_err(|e| e.to_string())?;
        }
        ModelStore::create_dir(dir, doc::grid(PARTS, PARTS)).map_err(|e| e.to_string())
    })();
    match opened {
        Ok(store) => {
            s.presentations = Some(Presentations::new(store.document().id.pid().0));
            s.store = Some(store);
            present_which(s, Which::Surface)?;
            tick(s);
            save(s, dir)?;
            Ok(view::READY.into())
        }
        Err(e) => {
            s.note = Some(e.clone());
            Err(e)
        }
    }
}

/// The presentation `which`, open.
fn open_id(s: &State, which: Which) -> Result<PresentationId, String> {
    id(s, which).ok_or_else(|| view::NOT_OPEN.to_string())
}

fn presentations(s: &mut State) -> Result<&mut Presentations, String> {
    s.presentations
        .as_mut()
        .ok_or_else(|| view::NO_BOARD.to_string())
}

pub(super) fn run(s: &mut State, action: &view::Action, dir: &Path) -> Result<String, String> {
    match action {
        view::Action::Open => open_example(s, dir),
        view::Action::Reopen => {
            let last_move = s.last_move.take();
            let population = std::mem::take(&mut s.population);
            *s = State {
                population,
                camera_count: s.camera_count,
                pictures: std::mem::take(&mut s.pictures),
                ..State::default()
            };
            if !dir.join("chunks").is_dir() {
                return Err(view::NOTHING_TO_REOPEN.into());
            }
            let (store, _) = ModelStore::open_dir(dir).map_err(|e| e.to_string())?;
            store.document().validate().map_err(|e| e.to_string())?;
            if let Some((edit, receipt)) = &last_move {
                verify_move(&store, edit, receipt)?;
            }
            s.last_move = last_move;
            let (open, input) = load(dir, store.document());
            s.presentations = Some(Presentations::new(store.document().id.pid().0));
            s.store = Some(store);
            let mut reopened = Vec::new();
            for (which, focus) in open {
                present_which(s, which)?;
                let i = open_id(s, which)?;
                presentations(s)?.focus(i, focus);
                reopened.push(which);
            }
            if let Some(owner) = input
                && let Some(i) = id(s, owner)
            {
                presentations(s)?.give_input(i);
            }
            tick(s);
            Ok(view::reopened(&reopened))
        }
        view::Action::Present { which } => {
            present_which(s, *which)?;
            tick(s);
            save(s, dir)?;
            Ok(match which {
                Which::Surface => view::PLACED,
                Which::Hud => view::PINNED,
            }
            .into())
        }
        view::Action::Close { which } => {
            let i = open_id(s, *which)?;
            presentations(s)?.close(i);
            set_id(s, *which, None);
            tick(s);
            save(s, dir)?;
            let other = which.other();
            Ok(view::closed(*which, id(s, other).map(|_| other)))
        }
        view::Action::Select { which, key } => {
            let store = s.store.as_ref().ok_or(view::NO_BOARD)?;
            let doc = store.document();
            let slot = doc
                .placements
                .keys()
                .find(|slot| slot.to_string() == **key)
                .copied()
                .ok_or(view::NO_OCCURRENCE)?;
            let said = view::selected(*which, &name(doc, slot));
            let i = open_id(s, *which)?;
            presentations(s)?.focus(i, Some(slot));
            save(s, dir)?;
            Ok(said)
        }
        view::Action::Input { which } => {
            let i = open_id(s, *which)?;
            presentations(s)?.give_input(i);
            save(s, dir)?;
            Ok(view::input_to(*which))
        }
        view::Action::Type { x } => {
            let (i, slot) = presentations(s)?
                .target()
                .ok_or_else(|| view::SELECT_FIRST.to_string())?;
            let which = which_of(s, i).ok_or(view::NOT_OPEN)?;
            let value = decimal(x).ok_or(view::NOT_A_NUMBER)?;
            let store = s.store.as_ref().ok_or(view::NO_BOARD)?;
            let doc = store.document();
            let from = doc
                .placements
                .get(&slot)
                .map(|p| p.pose)
                .ok_or(view::NO_OCCURRENCE)?;
            let said = view::typed(which, &name(doc, slot), &value.to_string());
            let [_, y, z] = from.coordinates();
            let ops = vec![DocOp::Move {
                slot,
                from,
                to: from.moved_to([Coordinate::typed(value), y, z]),
            }];
            accept(s, ops)?;
            tick(s);
            Ok(said)
        }
        view::Action::Cameras(count) => {
            if !matches!(*count, 0 | 1 | 2 | 8) {
                return Err("Choose 1, 2 or 8 views.".into());
            }
            if *count == 0 {
                s.pictures.clear();
                s.population.clear();
            } else if s.pictures.is_empty() {
                (s.population, s.pictures) = population();
            }
            s.camera_count = *count;
            Ok(format!("Open grid cameras · {count}"))
        }
        view::Action::Population => {
            if s.pictures.is_empty() {
                (s.population, s.pictures) = population();
            }
            s.camera_count = 2;
            Ok(view::POPULATED.into())
        }
    }
}

/// A presentation's lines: its anchor and layout, its focus, the revision it reads and what it
/// reads in its own layout.
fn lines_of(doc: &Document, p: &Presentations, q: &Presentation) -> Vec<Arc<str>> {
    let l = q.layout;
    let place = match q.anchor {
        Anchor::Model { frame, .. } => format!(
            "{}: anchored to {} in the model, {} × {} m, {} columns, {} lines",
            q.name,
            name(doc, frame),
            trim(l.size[0]),
            trim(l.size[1]),
            l.columns(),
            l.rows()
        ),
        Anchor::Screen { corner, offset } => {
            let px = l.pixels();
            format!(
                "{}: pinned {} px from the {} of the view, {} × {} px at scale {} ({} × {} pixels), {} columns, {} lines",
                q.name,
                trim(f64::from(offset[0])),
                corner.name(),
                trim(l.size[0]),
                trim(l.size[1]),
                trim(l.scale),
                trim(px[0]),
                trim(px[1]),
                l.columns(),
                l.rows()
            )
        }
    };
    let mut lines = vec![place];
    lines.push(match q.focus {
        Some(slot) => format!("{} focus: {}", q.name, name(doc, slot)),
        None => format!("{} focus: nothing selected", q.name),
    });
    if let Some((revision, shown)) = p.shown(q.id) {
        lines.push(format!(
            "{} reads revision {revision} of the content",
            q.name
        ));
        lines.extend(shown.iter().map(|line| format!("{} · {line}", q.name)));
    }
    lines.into_iter().map(Arc::from).collect()
}

/// The leases and the draw products.
fn lease_lines(p: &Presentations, seen: u64) -> Vec<Arc<str>> {
    let first = match p.leases(seen) {
        0 => "No presentation leases the content's draw product.".to_string(),
        1 => format!("1 presentation leases the draw product of revision {seen}."),
        n => format!(
            "{n} presentations lease the draw product of revision {seen}: one product, no copy."
        ),
    };
    let st = p.stats();
    let second = format!(
        "Draw products: {} made, {} reused by another presentation, {} released; {} resident, {} bytes",
        st.made,
        st.reused,
        st.released,
        p.resident(),
        p.resident_bytes()
    );
    vec![Arc::from(first), Arc::from(second)]
}

pub(super) fn view(s: &State) -> view::View {
    let note = s.note.as_deref().map(Arc::from);
    let pictures = s.pictures.iter().take(s.camera_count).cloned().collect();
    let population: Vec<Arc<str>> = s.population.iter().map(|l| Arc::from(l.as_str())).collect();
    let (Some(store), Some(p)) = (&s.store, &s.presentations) else {
        return view::View {
            population,
            pictures,
            note,
            ..view::View::default()
        };
    };
    let doc = store.document();
    let seen = store.seen();
    let occurrences = doc
        .placements
        .keys()
        .map(|slot| view::Occurrence {
            name: name(doc, *slot).into(),
            key: slot.to_string().into(),
        })
        .collect();
    let input = p.input().and_then(|i| which_of(s, i));
    let shown = Which::ALL
        .into_iter()
        .map(|which| {
            let open = id(s, which).and_then(|i| p.get(i));
            view::Presented {
                which,
                anchor: open.and_then(|q| {
                    let Anchor::Model { frame, at } = q.anchor else {
                        return None;
                    };
                    let [x, y, z] = doc.placements.get(&frame)?.pose.coordinates();
                    Some([
                        (x.metres + at[0]) * 100.,
                        (z.metres + at[2]) * 100.,
                        (y.metres + at[1]) * 100.,
                    ])
                }),
                readout: open
                    .and_then(|q| p.shown(q.id))
                    .map(|(revision, rows)| {
                        let mut lines: Vec<Arc<str>> =
                            vec![format!("{} · revision {revision}", which.name()).into()];
                        lines.extend(rows.into_iter().map(Arc::from));
                        lines
                    })
                    .unwrap_or_default(),
                open: open.is_some(),
                has_input: open.is_some() && input == Some(which),
                lines: open.map(|q| lines_of(doc, p, q)).unwrap_or_default(),
            }
        })
        .collect();
    let target = p.target().and_then(|(i, slot)| {
        let which = which_of(s, i)?;
        let [x, _, _] = doc.placements.get(&slot)?.pose.coordinates();
        Some(view::Target {
            which,
            name: name(doc, slot).into(),
            x: x.typed
                .map_or_else(|| trim(x.metres), |d| d.to_string())
                .into(),
        })
    });
    view::View {
        store: Some(view::Store {
            placements: doc.placements.len(),
            seen,
            revision: store.revision().short().into(),
        }),
        occurrences,
        presentations: shown,
        input,
        target,
        leases: lease_lines(p, seen),
        population,
        pictures,
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::Pid;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lince-presentations-{name}-{}-{}",
            std::process::id(),
            Pid::generate()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn has(lines: &[Arc<str>], text: &str) -> bool {
        lines.iter().any(|l| l.starts_with(text))
    }

    fn lines(v: &view::View, which: Which) -> Vec<Arc<str>> {
        v.presentations
            .iter()
            .find(|p| p.which == which)
            .map(|p| p.lines.clone())
            .unwrap_or_default()
    }

    fn key_of(v: &view::View, name: &str) -> Arc<str> {
        v.occurrences
            .iter()
            .find(|o| &*o.name == name)
            .map(|o| o.key.clone())
            .expect("listed")
    }

    fn ok(s: &mut State, action: view::Action, dir: &Path) -> String {
        run(s, &action, dir).expect("done")
    }

    #[test]
    fn the_pinned_move_reopens_with_its_exact_receipt_and_focus() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("board");
        let mut s = State::default();
        ok(&mut s, view::Action::Open, &dir);
        let which = Which::Hud;
        ok(&mut s, view::Action::Present { which }, &dir);
        let key = key_of(&view(&s), "Part 3");
        ok(&mut s, view::Action::Select { which, key }, &dir);
        ok(&mut s, view::Action::Input { which }, &dir);
        ok(&mut s, view::Action::Type { x: "0.75".into() }, &dir);
        let (edit, mut receipt) = s.last_move.clone().unwrap();
        ok(&mut s, view::Action::Reopen, &dir);
        let target = view(&s).target.unwrap();
        assert_eq!(target.which, Which::Hud);
        assert_eq!(&*target.name, "Part 3");
        assert_eq!(&*target.x, "0.75");
        let store = s.store.as_ref().unwrap();
        assert_eq!(store.receipt_at(1), Some(&receipt));
        receipt.digest[0] ^= 1;
        assert!(verify_move(store, &edit, &receipt).is_err());
    }

    /// Stage 009's showcase through the Program's part: the board on the surface, the HUD pinned
    /// as a second presentation; an x typed on the surface is read on the HUD at the same
    /// revision, one draw product leased by both; each keeps its own focus through a reopen;
    /// closing the HUD keeps the surface's lease, closing the surface leaves none and nothing
    /// resident, and the board stays at its revision.
    #[test]
    fn the_board_reads_alike_on_the_surface_and_the_hud_and_closing_releases_its_leases() {
        let dir = scratch("board");
        let mut s = State::default();
        assert_eq!(
            run(&mut s, &view::Action::Reopen, &dir),
            Err(view::NOTHING_TO_REOPEN.to_string())
        );
        assert_eq!(ok(&mut s, view::Action::Open, &dir), view::READY);
        let v = view(&s);
        assert_eq!(v.occurrences.len(), 4);
        assert!(has(
            &lines(&v, Which::Surface),
            "Surface: anchored to Part 1 in the model, 0.75 × 0.5 m, 48 columns, 16 lines"
        ));
        assert_eq!(v.input, Some(Which::Surface));
        assert!(has(
            &v.leases,
            "1 presentation leases the draw product of revision 0."
        ));

        assert_eq!(
            ok(&mut s, view::Action::Present { which: Which::Hud }, &dir),
            view::PINNED
        );
        let v = view(&s);
        let hud = lines(&v, Which::Hud);
        assert!(has(
            &hud,
            "HUD: pinned 24 px from the top right of the view, 320 × 160 px at scale 2 (640 × 320 pixels), 40 columns, 8 lines"
        ));
        assert!(has(&hud, "HUD reads revision 0 of the content"));
        assert!(has(&hud, "HUD · Part 2 at (0.5, 0, 0) m"));
        assert!(has(
            &v.leases,
            "2 presentations lease the draw product of revision 0: one product, no copy."
        ));
        assert!(has(
            &v.leases,
            "Draw products: 1 made, 1 reused by another presentation, 0 released; 1 resident"
        ));
        assert_eq!(v.input, Some(Which::Surface), "the HUD did not take input");

        // Each its own focus; the surface, which has input, is typed on.
        let (b, c) = (key_of(&v, "Part 2"), key_of(&v, "Part 3"));
        assert_eq!(
            ok(
                &mut s,
                view::Action::Select {
                    which: Which::Surface,
                    key: b
                },
                &dir
            ),
            "The surface selected Part 2."
        );
        assert_eq!(
            ok(
                &mut s,
                view::Action::Select {
                    which: Which::Hud,
                    key: c
                },
                &dir
            ),
            "The HUD selected Part 3."
        );
        let v = view(&s);
        assert!(has(&lines(&v, Which::Surface), "Surface focus: Part 2"));
        assert!(has(&lines(&v, Which::Hud), "HUD focus: Part 3"));
        assert_eq!(v.target.as_ref().map(|t| &*t.name), Some("Part 2"));
        assert_eq!(v.target.as_ref().map(|t| &*t.x), Some("0.5"));
        assert_eq!(
            ok(&mut s, view::Action::Type { x: "0.75".into() }, &dir),
            "Typed on the surface: Part 2 is at x = 0.75 m."
        );
        let v = view(&s);
        assert!(has(
            &lines(&v, Which::Hud),
            "HUD reads revision 1 of the content"
        ));
        assert!(has(
            &lines(&v, Which::Hud),
            "HUD · Part 2 at (0.75, 0, 0) m"
        ));
        assert!(has(
            &lines(&v, Which::Surface),
            "Surface · Part 2 at (0.75, 0, 0) m"
        ));
        assert!(has(
            &v.leases,
            "Draw products: 2 made, 2 reused by another presentation, 1 released; 1 resident"
        ));

        // Reopened: the store and the presentations' own file only.
        assert_eq!(
            ok(&mut s, view::Action::Reopen, &dir),
            "Reopened the parts board: the surface and the HUD are open where they were."
        );
        let v = view(&s);
        assert!(has(&lines(&v, Which::Surface), "Surface focus: Part 2"));
        assert!(has(&lines(&v, Which::Hud), "HUD focus: Part 3"));
        assert!(has(
            &lines(&v, Which::Hud),
            "HUD · Part 2 at (0.75, 0, 0) m"
        ));
        assert_eq!(v.input, Some(Which::Surface));

        // Input to the HUD, then closing it: input returns, the surface keeps its lease.
        assert_eq!(
            ok(&mut s, view::Action::Input { which: Which::Hud }, &dir),
            "Input goes to the HUD."
        );
        assert_eq!(view(&s).target.map(|t| t.which), Some(Which::Hud));
        assert_eq!(
            ok(&mut s, view::Action::Close { which: Which::Hud }, &dir),
            "Closed the HUD. The surface keeps its lease."
        );
        let v = view(&s);
        assert_eq!(v.input, Some(Which::Surface));
        assert!(lines(&v, Which::Hud).is_empty());
        assert!(has(
            &v.leases,
            "1 presentation leases the draw product of revision 1."
        ));
        assert!(has(
            &v.leases,
            "Draw products: 1 made, 1 reused by another presentation, 0 released; 1 resident"
        ));
        assert_eq!(
            run(&mut s, &view::Action::Close { which: Which::Hud }, &dir),
            Err(view::NOT_OPEN.to_string())
        );

        // Closing the surface too: no lease, nothing resident, the board at its revision.
        assert_eq!(
            ok(
                &mut s,
                view::Action::Close {
                    which: Which::Surface
                },
                &dir
            ),
            view::closed(Which::Surface, None)
        );
        let v = view(&s);
        assert_eq!(v.input, None);
        assert!(has(
            &v.leases,
            "No presentation leases the content's draw product."
        ));
        assert!(has(
            &v.leases,
            "Draw products: 1 made, 1 reused by another presentation, 1 released; 0 resident, 0 bytes"
        ));
        assert_eq!(v.store.as_ref().map(|st| st.seen), Some(1));
        assert_eq!(v.store.as_ref().map(|st| st.placements), Some(4));
        assert_eq!(
            run(&mut s, &view::Action::Type { x: "1".into() }, &dir),
            Err(view::SELECT_FIRST.to_string())
        );

        // A second view of 10,000 occurrences allocates no instance memory.
        assert_eq!(ok(&mut s, view::Action::Population, &dir), view::POPULATED);
        let v = view(&s);
        assert!(has(&v.population, "One view of 10,000 occurrences draws "));
        assert!(has(
            &v.population,
            "Two views of 10,000 occurrences: GPU instance memory unchanged, "
        ));
        assert!(has(
            &v.population,
            "Copies per view of the instances would add 720,000 bytes for the second view."
        ));
        drop(s);
        std::fs::remove_dir_all(&dir).expect("removed");
        std::fs::remove_file(presentations_file(&dir)).expect("removed");
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use lince_content::{
        harness::{StageDouble, headless_content},
        reactive::RtExt,
    };
    use lince_wire::{Lod, ShellRequest, UiEvent};
    use lince_workspace::{
        model::Model,
        scene::{self, Command},
    };
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn pin_keeps_the_live_face_draft_and_enter_publishes_one_revision_for_both_views() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("board");
        let state = Rc::new(RefCell::new(State::default()));
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(content, block, [1280., 720.]);
        let root = d.w().rt.root();
        let model = Rc::new(Model::new(d.w(), root));
        let shown = d.w().signal(Arc::new(scene::View::default()));
        let board = state.clone();
        let host = Rc::new(scene::Host {
            view: Rc::new(move |w| w.get(shown)),
            status: Rc::new(|_| "".into()),
            run: Rc::new(move |w, _, action| {
                let Command::Presentations(action) = action else {
                    panic!("unexpected command")
                };
                let mut board = board.borrow_mut();
                run(&mut board, &action, &dir).unwrap();
                w.set(
                    shown,
                    Arc::new(scene::View {
                        presentations: view(&board),
                        ..Default::default()
                    }),
                );
            }),
        });
        d.w().set_ext(host.clone());
        d.send(UiEvent::ItemBlock {
            first: 100,
            count: 16,
        });
        d.w().add_item(
            1,
            "Inspector",
            Rc::new(move |w, item, parent| scene::section(w, parent, &model, item)),
        );
        d.place(1, [0., 0.], [320., 600.], Lod::Live);
        d.pump();
        let action = |d: &mut StageDouble, action| {
            (host.run)(d.w(), 1, Command::Presentations(action));
            d.pump();
        };
        action(&mut d, view::Action::Open);
        let key = |name: &str| {
            view(&state.borrow())
                .occurrences
                .into_iter()
                .find(|p| &*p.name == name)
                .unwrap()
                .key
        };
        action(
            &mut d,
            view::Action::Select {
                which: Which::Surface,
                key: key("Part 2"),
            },
        );
        let (surface, field) = d.c.w.focus.expect("the face owns a live field");
        assert!(d.shell.iter().any(
            |r| matches!(r, ShellRequest::Declare {item, size, pose, layer:0, ..}
            if *item == surface && *size == [480.,320.] && pose.scale == 75./480.)
        ));
        assert_eq!(d.c.w.field_text(field), Some("0.5"));
        d.press(0xff57); // End
        d.press('7' as u32);
        assert_eq!(d.c.w.field_text(field), Some("0.57"));
        let draft = d.w().field_value(field).unwrap();
        action(&mut d, view::Action::Present { which: Which::Hud });
        let hud = d
            .shell
            .iter()
            .find_map(|r| match r {
                ShellRequest::Pin {
                    item,
                    pin: Some(pin),
                } if pin.anchor == [1., 0.] && pin.offset == [-24., 24.] => Some(*item),
                _ => None,
            })
            .expect("HUD pinned at the upper right");
        assert_ne!(hud, surface);
        action(
            &mut d,
            view::Action::Select {
                which: Which::Hud,
                key: key("Part 3"),
            },
        );
        assert_eq!(d.c.w.focus, Some((surface, field)));
        assert_eq!(d.w().field_value(field).unwrap(), draft);
        assert_eq!(state.borrow().store.as_ref().unwrap().seen(), 0);
        d.press(0xff0d); // Enter
        {
            let board = state.borrow();
            assert_eq!(board.store.as_ref().unwrap().seen(), 1);
            let p = board.presentations.as_ref().unwrap();
            assert_eq!((p.leases(0), p.leases(1), p.resident()), (0, 2, 1));
            assert_eq!(
                (p.stats().made, p.stats().reused, p.stats().released),
                (2, 2, 1)
            );
            for item in [surface, hud] {
                let rows = &d.c.w.rows;
                let count = rows
                    .text
                    .iter()
                    .filter(|(n, t)| {
                        rows.item[**n as usize] == item && &*t.text == "Part 2 at (0.57, 0, 0) m"
                    })
                    .count();
                assert_eq!(count, 1, "one live readout of the new coordinate");
            }
        }
        action(&mut d, view::Action::Input { which: Which::Hud });
        assert_eq!(d.c.w.focus.map(|f| f.0), Some(hud));
        action(&mut d, view::Action::Close { which: Which::Hud });
        assert!(!d.c.w.items.contains_key(&hud));
        let (owner, field) = d.c.w.focus.unwrap();
        assert_eq!(owner, surface);
        assert_eq!(d.c.w.field_text(field), Some("0.57"));
        {
            let board = state.borrow();
            let p = board.presentations.as_ref().unwrap();
            assert_eq!((p.leases_held(), p.resident()), (1, 1));
        }
        action(
            &mut d,
            view::Action::Close {
                which: Which::Surface,
            },
        );
        assert!(!d.c.w.items.contains_key(&surface));
        let board = state.borrow();
        let p = board.presentations.as_ref().unwrap();
        assert_eq!(
            (p.leases_held(), p.resident(), p.resident_bytes()),
            (0, 0, 0)
        );
        assert_eq!(board.store.as_ref().unwrap().seen(), 1);
    }
}
