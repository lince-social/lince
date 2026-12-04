//! The interface configuration file while the program runs (the components' `shortcuts::file`; parity
//! SK78–SK80, SK91–SK100): `interface.lingua` is watched, read again when it changes elsewhere,
//! and its window layout is saved from the layout editor.
//!
//! - **Watching** (inotify on the file's folder, and on its target's folder when the file is a
//!   symbolic link): a change to the file wakes the reader, which waits for the burst to end —
//!   150 ms after the last change, at most 500 ms after the first — and reads the file once. Both
//!   threads sleep in the kernel between changes; nothing polls.
//! - **Accepting** (on the Content thread): contents that read as a whole become the active
//!   settings — the bindings (the Stage rebinds, the model follows), the window layout, and what
//!   the Stage keeps of the input settings — and the revision counts one more. Contents that do
//!   not read, or a file that vanished, change nothing: the last accepted settings stay, the
//!   status says why, and a notice says it once per reason. The same contents put back clear it.
//! - **Saving the window layout**: off the Content thread, into the document the file holds now
//!   (its bindings and other fields kept), refused when the file is no longer what was last
//!   accepted; replaced whole.
//!
//! The program's own saves come back through the watcher as contents already active: they count
//! as a revision and change nothing else.

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use lince_content::reactive::RtExt;
use lince_content::world::World;
use lince_workspace::keys::Bindings;
use lince_workspace::shortcuts::file::{Host, Interface, MISSING, Status};
use lince_workspace::shortcuts::layout::{self, Values};
use serde_json::{Map, Value};

use super::Shared;
use crate::input_settings::InputSettings;

/// A burst of changes is read once: this long after its last change, and at most [`BURST`] after
/// its first (SK78).
const QUIET: Duration = Duration::from_millis(150);
const BURST: Duration = Duration::from_millis(500);
/// What a save answers when the file is not what was last accepted (SK60).
pub const CHANGED_ON_DISK: &str =
    "Interface configuration changed on disk. Reload it before saving this draft.";

/// What wakes the reader.
enum Wake {
    /// The watcher saw the file change.
    Changed,
    /// "Read configuration now".
    Now,
}

/// What the Program keeps of the file, a World extension so that the reader's answers find it.
struct State {
    path: PathBuf,
    wake: mpsc::Sender<Wake>,
    /// The contents last accepted: what the active settings were read from (none: defaults).
    source: RefCell<Option<Vec<u8>>>,
    /// Why the file does not read now, if it does not.
    error: RefCell<Option<Arc<str>>>,
    /// Why changes made elsewhere are not noticed, if they are not.
    unwatched: Option<Arc<str>>,
    /// The input settings the Stage has.
    input: RefCell<InputSettings>,
}

fn ratio_of(v: &Value) -> Option<layout::Ratio> {
    let pair = v.as_array()?;
    let [n, d] = &pair[..] else { return None };
    Some([
        u16::try_from(n.as_u64()?).ok()?,
        u16::try_from(d.as_u64()?).ok()?,
    ])
}

fn ratios_of(v: &Value) -> Option<Vec<layout::Ratio>> {
    v.as_array()?.iter().map(ratio_of).collect()
}

/// The window layout of a document's fields, under the product's names: a field left out keeps
/// its default; one that does not read, or a layout that breaks a rule, refuses the document.
pub fn layout_of(doc: &Map<String, Value>) -> Result<Values, String> {
    let mut v = Values::default();
    if let Some(list) = doc.get("width_presets") {
        v.width_presets = ratios_of(list).ok_or("The width presets are not fractions.")?;
    }
    if let Some(list) = doc.get("height_presets") {
        v.height_presets = ratios_of(list).ok_or("The row height presets are not fractions.")?;
    }
    if let Some(r) = doc.get("default_width") {
        v.default_width = ratio_of(r).ok_or(layout::BAD_DEFAULT)?;
    }
    if let Some(n) = doc.get("move_step") {
        v.move_step = n
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or(layout::BAD_MOVE)?;
    }
    if let Some(n) = doc.get("resize_step") {
        v.resize_step = n
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or(layout::BAD_RESIZE)?;
    }
    if let Some(n) = doc.get("gaps") {
        v.gaps = n
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .ok_or(layout::BAD_GAP)?;
    }
    if let Some(opening) = doc.get("application_opening") {
        v.maximized = match opening.as_str() {
            Some("normal") => false,
            Some("maximized") => true,
            _ => return Err("New application windows open normal or maximized.".into()),
        };
    }
    if let Some(on) = doc.get("workspace_back_and_forth") {
        v.back_and_forth = on
            .as_bool()
            .ok_or("Back-and-forth workspace switching is on or off.")?;
    }
    v.validate()?;
    Ok(v)
}

/// Writes the window layout into a document's fields, under the product's names.
pub fn put_layout(doc: &mut Map<String, Value>, v: &Values) {
    let ratios = |list: &[layout::Ratio]| {
        Value::Array(
            list.iter()
                .map(|r| serde_json::json!([r[0], r[1]]))
                .collect(),
        )
    };
    doc.insert("width_presets".into(), ratios(&v.width_presets));
    doc.insert("height_presets".into(), ratios(&v.height_presets));
    doc.insert(
        "default_width".into(),
        serde_json::json!([v.default_width[0], v.default_width[1]]),
    );
    doc.insert("move_step".into(), Value::from(v.move_step));
    doc.insert("resize_step".into(), Value::from(v.resize_step));
    doc.insert("gaps".into(), Value::from(v.gaps));
    doc.insert(
        "application_opening".into(),
        Value::from(if v.maximized { "maximized" } else { "normal" }),
    );
    doc.insert(
        "workspace_back_and_forth".into(),
        Value::from(v.back_and_forth),
    );
}

/// Everything a file's contents say, or why they are refused as a whole.
fn decode(
    table: &[lince_workspace::keys::CommandDef],
    bytes: &[u8],
) -> Result<(Bindings, Values, InputSettings), String> {
    let bindings = crate::commands::decode(table, bytes)?;
    let doc = crate::commands::fields(bytes)?;
    Ok((
        bindings,
        layout_of(&doc)?,
        crate::input_settings::decode(&doc),
    ))
}

/// The file as it is on disk: its bytes, none when there is no file.
fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// The status of a file that reads (or is not there yet), watched or not.
fn at_rest(state: &State, exists: bool) -> Status {
    match (&state.unwatched, exists) {
        (Some(why), _) => Status::Unwatched(why.clone()),
        (None, true) => Status::Watched,
        (None, false) => Status::NotSaved,
    }
}

/// The file does not read: the last accepted settings stay; a notice says why, once per reason.
fn keep(w: &mut World, state: &State, file: &Interface, why: &str) {
    let why: Arc<str> = Arc::from(why);
    let before = state.error.replace(Some(why.clone()));
    if before.as_ref() != Some(&why) {
        w.notices.push(Arc::from(format!(
            "Interface configuration: last accepted settings remain active: {why}"
        )));
    }
    w.set(file.status, Status::Kept(why));
}

/// Makes accepted settings the active ones: the Stage rebinds and the model follows when the
/// bindings changed; the layout and the Stage's input settings likewise.
fn activate(
    w: &mut World,
    sh: &Shared,
    state: &State,
    file: &Interface,
    bindings: Bindings,
    values: Values,
    input: InputSettings,
) {
    let (table, before, session) = {
        let f = sh.feed.borrow();
        (f.table.clone(), f.bindings.clone(), f.logout.is_some())
    };
    if bindings != before {
        let (old, new) = (
            crate::commands::stage_bindings(&table, &before, session),
            crate::commands::stage_bindings(&table, &bindings, session),
        );
        sh.adder.bind(crate::commands::rebind(&old, &new));
        sh.feed.borrow_mut().bindings = bindings.clone();
        super::set_commands(w);
        let m = sh.components.model();
        w.set(m.bindings, bindings);
    }
    let had = state.input.replace(input.clone());
    if had != input {
        let job: crate::desktop_settings::StageJob =
            Box::new(move |stage: &mut dyn crate::desktop_settings::StageSide| {
                for why in stage.apply(&input) {
                    eprintln!("lince-interface: interface settings: {why}");
                }
            });
        let _ = sh.adder.desktop(job);
    }
    w.set(file.layout, values);
}

/// One more accepted revision.
fn count(w: &mut World, file: &Interface) {
    let n = w.peek(file.revision).unwrap_or(1);
    w.set(file.revision, n.saturating_add(1));
}

/// What the reader found, on the Content thread.
fn accept(w: &mut World, found: Result<Option<Vec<u8>>, String>) {
    let (Some(sh), Some(state)) = (w.ext::<Shared>(), w.ext::<State>()) else {
        return;
    };
    let file = Interface::of(w);
    let bytes = match found {
        Err(why) => return keep(w, &state, &file, &why),
        Ok(None) if state.source.borrow().is_some() => return keep(w, &state, &file, MISSING),
        Ok(None) => {
            *state.error.borrow_mut() = None;
            return w.set(file.status, at_rest(&state, false));
        }
        Ok(Some(bytes)) => bytes,
    };
    let same = state.source.borrow().as_deref() == Some(&bytes[..]);
    if !same {
        let table = sh.feed.borrow().table.clone();
        match decode(&table, &bytes) {
            Err(why) => return keep(w, &state, &file, &why),
            Ok((bindings, values, input)) => {
                *state.source.borrow_mut() = Some(bytes);
                activate(w, &sh, &state, &file, bindings, values, input);
                count(w, &file);
            }
        }
    }
    *state.error.borrow_mut() = None;
    w.set(file.status, at_rest(&state, true));
}

/// The reader: woken by the watcher or by "Read configuration now", it lets a burst of changes
/// end, reads the file once and hands what it found to the Content thread. One reader: a second
/// read never starts while one runs.
fn reader(path: PathBuf, woken: mpsc::Receiver<Wake>, poster: lince_content::jobs::Poster) {
    while let Ok(first) = woken.recv() {
        if matches!(first, Wake::Changed) {
            let began = Instant::now();
            loop {
                let left = BURST.saturating_sub(began.elapsed());
                if left.is_zero() {
                    break;
                }
                match woken.recv_timeout(QUIET.min(left)) {
                    Ok(Wake::Changed) => {}
                    Ok(Wake::Now) | Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        }
        let found = read(&path);
        poster.post(move |w: &mut World| accept(w, found));
    }
}

/// A folder and the file name in it a watch is for.
fn place(path: &Path) -> Option<(PathBuf, OsString)> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty())?;
    Some((dir.to_path_buf(), path.file_name()?.to_os_string()))
}

/// Starts the watcher: the file's folder for the file's name, and — when the file is a symbolic
/// link — its target's folder for the target's name, even a target that does not exist yet
/// (SK79). Each change to one of them wakes the reader.
fn watch(path: &Path, wake: mpsc::Sender<Wake>) -> Result<(), String> {
    use rustix::fs::inotify;
    let fd = inotify::init(inotify::CreateFlags::CLOEXEC).map_err(|e| e.to_string())?;
    let flags = inotify::WatchFlags::CLOSE_WRITE
        | inotify::WatchFlags::MOVED_TO
        | inotify::WatchFlags::MOVED_FROM
        | inotify::WatchFlags::CREATE
        | inotify::WatchFlags::DELETE;
    let mut watched: Vec<(i32, OsString)> = Vec::new();
    let (dir, name) = place(path).ok_or("The interface configuration has no folder.")?;
    let wd = inotify::add_watch(&fd, dir.as_path(), flags).map_err(|e| e.to_string())?;
    watched.push((wd, name));
    if let Ok(target) = std::fs::read_link(path) {
        let target = if target.is_absolute() {
            target
        } else {
            dir.join(target)
        };
        if let Some((dir, name)) = place(&target)
            && let Ok(wd) = inotify::add_watch(&fd, dir.as_path(), flags)
        {
            watched.push((wd, name));
        }
    }
    std::thread::Builder::new()
        .name("interface-watch".into())
        .spawn(move || {
            use std::os::unix::ffi::OsStrExt;
            let mut buf = [std::mem::MaybeUninit::<u8>::uninit(); 4096];
            let mut events = inotify::Reader::new(&fd, &mut buf);
            loop {
                let ours = match events.next() {
                    Ok(event) => event.file_name().is_some_and(|n| {
                        watched
                            .iter()
                            .any(|(wd, name)| *wd == event.wd() && name.as_bytes() == n.to_bytes())
                    }),
                    Err(rustix::io::Errno::INTR) => false,
                    Err(_) => return,
                };
                if ours && wake.send(Wake::Changed).is_err() {
                    return;
                }
            }
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The components' requests of the file.
struct FileHost;

impl Host for FileHost {
    fn read_now(&self, w: &mut World) {
        let Some(state) = w.ext::<State>() else {
            return;
        };
        let file = Interface::of(w);
        if state.wake.send(Wake::Now).is_ok() {
            w.set(file.status, Status::Reading);
        } else {
            w.set(
                file.status,
                Status::Unwatched(Arc::from("The configuration reader stopped.")),
            );
        }
    }

    fn save_layout(&self, w: &mut World, values: Values) {
        let Some(state) = w.ext::<State>() else {
            return;
        };
        let (path, accepted) = (state.path.clone(), state.source.borrow().clone());
        let poster = w.poster();
        let spawned = std::thread::Builder::new()
            .name("layout-save".into())
            .spawn(move || {
                let written = (|| -> Result<Vec<u8>, String> {
                    if read(&path)? != accepted {
                        return Err(CHANGED_ON_DISK.into());
                    }
                    crate::commands::update_fields(&path, |doc| put_layout(doc, &values))?;
                    read(&path)?.ok_or_else(|| MISSING.to_string())
                })();
                poster.post(move |w: &mut World| saved(w, written));
            });
        if spawned.is_err() {
            w.notices
                .push(Arc::from("The window layout could not be saved."));
        }
    }
}

/// A layout save's answer, on the Content thread: what was written is the accepted contents.
fn saved(w: &mut World, written: Result<Vec<u8>, String>) {
    let (Some(sh), Some(state)) = (w.ext::<Shared>(), w.ext::<State>()) else {
        return;
    };
    let file = Interface::of(w);
    let bytes = match written {
        Ok(bytes) => bytes,
        Err(why) => {
            return w.notices.push(Arc::from(format!(
                "The window layout could not be saved: {why}"
            )));
        }
    };
    let table = sh.feed.borrow().table.clone();
    match decode(&table, &bytes) {
        Ok((bindings, values, input)) => {
            *state.source.borrow_mut() = Some(bytes);
            *state.error.borrow_mut() = None;
            activate(w, &sh, &state, &file, bindings, values, input);
            count(w, &file);
            w.set(file.status, at_rest(&state, true));
            w.notices.push(Arc::from("Window layout: Saved."));
        }
        Err(why) => w.notices.push(Arc::from(format!(
            "The window layout was written but does not read back: {why}"
        ))),
    }
}

/// Starts following the file of `shared`'s feed: the components' [`Interface`] gets its status, the
/// layout the file holds and its host; the reader and the watcher start. A run whose bindings
/// file has no folder (a test's) follows nothing: the components say no file is selected.
pub fn install(w: &mut World, shared: &Rc<Shared>) {
    let path = shared.feed.borrow().bindings_path.clone();
    if !path.parent().is_some_and(Path::is_dir) {
        return;
    }
    let file = Interface::of(w);
    let found = read(&path);
    let refused = shared.feed.borrow().bindings_error.clone();
    let table = shared.feed.borrow().table.clone();
    let (source, values, input, error): (Option<Vec<u8>>, Values, InputSettings, Option<Arc<str>>) =
        match (&found, &refused) {
            (Err(why), _) => (
                None,
                Values::default(),
                InputSettings::default(),
                Some(Arc::from(why.as_str())),
            ),
            (Ok(_), Some(why)) => (
                None,
                Values::default(),
                InputSettings::default(),
                Some(why.clone()),
            ),
            (Ok(None), None) => (None, Values::default(), InputSettings::default(), None),
            (Ok(Some(bytes)), None) => match decode(&table, bytes) {
                Ok((_, values, input)) => (Some(bytes.clone()), values, input, None),
                Err(why) => (
                    None,
                    Values::default(),
                    crate::commands::fields(bytes)
                        .map(|doc| crate::input_settings::decode(&doc))
                        .unwrap_or_default(),
                    Some(Arc::from(why)),
                ),
            },
        };
    let (wake, woken) = mpsc::channel();
    let unwatched = watch(&path, wake.clone()).err().map(Arc::from);
    let poster = w.poster();
    let reading = path.clone();
    let unread: Option<Arc<str>> = std::thread::Builder::new()
        .name("interface-config".into())
        .spawn(move || reader(reading, woken, poster))
        .err()
        .map(|e| Arc::from(e.to_string()));
    let exists = matches!(found, Ok(Some(_)));
    let state = Rc::new(State {
        path,
        wake,
        source: RefCell::new(source),
        error: RefCell::new(error.clone()),
        unwatched: unwatched.or(unread),
        input: RefCell::new(input),
    });
    w.set(file.layout, values);
    w.set(
        file.status,
        match &error {
            Some(why) => Status::Kept(why.clone()),
            None => at_rest(&state, exists),
        },
    );
    if let Some(why) = &error
        && refused.is_none()
    {
        w.notices.push(Arc::from(format!(
            "Interface configuration: defaults remain active: {why}"
        )));
    }
    w.set_ext(state);
    file.set_host(Rc::new(FileHost));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_reads_under_the_products_names_and_writes_back_the_same() {
        let doc = serde_json::json!({
            "width_presets": [[1, 1], [1, 2]],
            "height_presets": [[1, 3], [2, 3]],
            "default_width": [2, 3],
            "move_step": 32,
            "resize_step": 48,
            "gaps": 8,
            "application_opening": "maximized",
            "workspace_back_and_forth": true,
        });
        let v = layout_of(doc.as_object().expect("an object")).expect("a layout");
        assert_eq!(
            v,
            Values {
                width_presets: vec![[1, 1], [1, 2]],
                height_presets: vec![[1, 3], [2, 3]],
                default_width: [2, 3],
                move_step: 32,
                resize_step: 48,
                gaps: 8,
                maximized: true,
                back_and_forth: true
            }
        );
        let mut out = Map::new();
        put_layout(&mut out, &v);
        assert_eq!(Value::Object(out), doc);
        assert_eq!(layout_of(&Map::new()), Ok(Values::default()));
        let bad = serde_json::json!({ "gaps": 300 });
        assert_eq!(
            layout_of(bad.as_object().expect("an object")),
            Err(layout::BAD_GAP.to_string())
        );
        let bad = serde_json::json!({ "width_presets": [[3, 2]] });
        assert!(layout_of(bad.as_object().expect("an object")).is_err());
    }

    #[test]
    fn a_watch_names_the_folder_and_the_file() {
        assert_eq!(
            place(Path::new("/data/interface.lingua")),
            Some((PathBuf::from("/data"), OsString::from("interface.lingua")))
        );
        assert_eq!(place(Path::new("interface.lingua")), None);
    }
}
