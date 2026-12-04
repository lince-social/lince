//! The threads' drafts kept beside the workspace (Boards' T84, T85; P-72): every thread's unsent
//! text, mentions and attached items, as `lince_boards`' `Drafts` holds them, saved to one
//! file of the data directory and given back at start.
//!
//! - **Saved** when the drafts' revision moves, at most every 250 ms (one Content timer: a burst
//!   of typing copies the drafts once, never per keystroke), by a writer thread that runs lowered
//!   (file work never competes with the frontend, `05n` §7): the newest list replaces one not yet
//!   written, the file is written whole beside itself, made owner-only and renamed over the old
//!   one, then the directory synced.
//! - **Restored** at start: a draft over its limits is refused by Boards' `restore`, and each
//!   refusal is a notice. A file that cannot be read (too large, not a regular file, invalid) is
//!   kept untouched and nothing is saved this run (the notice says so), as the notice log does
//!   with its own history (N42).
//!
//! The file is the Program's data directory's (`<data>/thread-drafts.json`), never the owner's
//! Lince data: runs use the dev data directory and tests a temporary one.

use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc;

use lince_boards::threads::drafts::SavedDraft;
use lince_content::reactive::RtExt;
use lince_content::world::World;
use serde_json::{Value as J, json};

/// The drafts' file, in the data directory.
pub const FILE: &str = "thread-drafts.json";
/// A file larger than this is not read (128 drafts of 64 KiB text and their parts fit well).
const MAX_BYTES: u64 = 16 << 20;
/// At most one save in this long while the drafts change.
const EVERY_NS: u64 = 250_000_000;
/// The file format's version.
const VERSION: u64 = 1;

/// The drafts as the file holds them.
pub fn encode(drafts: &[SavedDraft]) -> Vec<u8> {
    let list: Vec<J> = drafts
        .iter()
        .map(|d| json!({ "thread": d.thread, "text": &*d.text, "mentions": d.mentions.iter().map(|&(a, b, r)| json!([a, b, r])).collect::<Vec<J>>(), "parts": d.parts }))
        .collect();
    serde_json::to_vec(&json!({ "version": VERSION, "drafts": list })).unwrap_or_default()
}

/// The drafts a file's bytes hold; any entry that does not read makes the whole file unreadable
/// (it is kept untouched).
pub fn decode(bytes: &[u8]) -> Result<Vec<SavedDraft>, String> {
    let v: J = serde_json::from_slice(bytes).map_err(|e| format!("the file is not JSON: {e}"))?;
    if v.get("version").and_then(J::as_u64) != Some(VERSION) {
        return Err("the file is of another version".into());
    }
    let list = v
        .get("drafts")
        .and_then(J::as_array)
        .ok_or("the file has no drafts list")?;
    list.iter()
        .map(|d| {
            let thread = d
                .get("thread")
                .and_then(J::as_u64)
                .ok_or("a draft has no thread")?;
            let text = d
                .get("text")
                .and_then(J::as_str)
                .ok_or("a draft has no text")?;
            let mentions = d
                .get("mentions")
                .and_then(J::as_array)
                .ok_or("a draft has no mentions list")?
                .iter()
                .map(|m| match m.as_array().map(Vec::as_slice) {
                    Some([a, b, r]) => match (a.as_u64(), b.as_u64(), r.as_u64()) {
                        (Some(a), Some(b), Some(r))
                            if a <= u64::from(u32::MAX) && b <= u64::from(u32::MAX) =>
                        {
                            Ok((a as u32, b as u32, r))
                        }
                        _ => Err("a mention does not read"),
                    },
                    _ => Err("a mention does not read"),
                })
                .collect::<Result<Vec<_>, _>>()?;
            let parts = d
                .get("parts")
                .and_then(J::as_array)
                .ok_or("a draft has no parts list")?
                .iter()
                .map(|p| p.as_str().map(str::to_string).ok_or("a part does not read"))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(SavedDraft {
                thread,
                text: Arc::from(text),
                mentions,
                parts,
            })
        })
        .collect::<Result<Vec<_>, &str>>()
        .map_err(str::to_string)
}

/// The drafts kept in `path`: none when there is no file; why not when it cannot be read.
pub fn read(path: &Path) -> Result<Vec<SavedDraft>, String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.is_file() {
        return Err("it is not a regular file".into());
    }
    if meta.len() > MAX_BYTES {
        return Err("it is too large".into());
    }
    decode(&std::fs::read(path).map_err(|e| e.to_string())?)
}

/// Writes the drafts off the Content thread (see the module's notes).
#[derive(Clone, Debug)]
pub struct Writer {
    tx: mpsc::Sender<Vec<SavedDraft>>,
}

impl Writer {
    /// Starts the writer for `path`; `lower` runs first on its thread.
    pub fn spawn(path: PathBuf, lower: Box<dyn FnOnce() + Send>) -> io::Result<Writer> {
        let (tx, rx) = mpsc::channel::<Vec<SavedDraft>>();
        std::thread::Builder::new()
            .name("thread-drafts".into())
            .spawn(move || {
                lower();
                while let Ok(mut drafts) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        drafts = newer;
                    }
                    if let Err(e) = write_atomically(&path, &encode(&drafts)) {
                        eprintln!("lince-interface: the threads' drafts could not be saved: {e}");
                    }
                }
            })?;
        Ok(Writer { tx })
    }

    pub fn save(&self, drafts: Vec<SavedDraft>) {
        let _ = self.tx.send(drafts);
    }
}

/// Writes `bytes` beside `path`, owner-only, then renames the file over it and syncs the
/// directory: a crash leaves the old file or the new one, never half of one.
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("the file has no directory"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    std::fs::File::open(dir)?.sync_all()
}

/// Gives the boards their kept drafts back (`saved`, or why the file could not be read) and saves
/// them through `writer` whenever they change, at most every 250 ms. Without a writer (the file
/// could not be read, or no data directory) nothing is saved. Call after `boards::install`.
pub fn keep(w: &mut World, saved: Result<Vec<SavedDraft>, String>, writer: Option<Writer>) {
    let Some(b) = w.ext::<crate::boards::Installed>() else {
        return;
    };
    let drafts = b.boards.drafts();
    let writer = match saved {
        Ok(saved) => {
            for why in drafts.restore(w, saved) {
                w.notices.push(Arc::from(why));
            }
            writer
        }
        Err(why) => {
            w.notices.push(Arc::from(format!("Could not open the threads' drafts; the file is kept and drafts are not saved this session: {why}")));
            None
        }
    };
    let Some(writer) = writer else { return };
    let last = Rc::new(Cell::new(w.peek(drafts.revision).unwrap_or(0)));
    let waiting = Rc::new(Cell::new(false));
    let root = w.rt.root();
    w.within(root, |w| {
        w.effect(move |w| {
            let rev = w.get(drafts.revision);
            if rev == last.get() || waiting.get() {
                return;
            }
            waiting.set(true);
            let (drafts, last, waiting, writer) = (
                drafts.clone(),
                last.clone(),
                waiting.clone(),
                writer.clone(),
            );
            w.after(EVERY_NS, move |w| {
                waiting.set(false);
                let rev = w.peek(drafts.revision).unwrap_or(0);
                if rev != last.get() {
                    last.set(rev);
                    writer.save(drafts.saved());
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(thread: u64, text: &str) -> SavedDraft {
        SavedDraft {
            thread,
            text: Arc::from(text),
            mentions: vec![(0, 3, 42)],
            parts: vec![r#"{"kind":"text","text":"a note"}"#.into()],
        }
    }

    #[test]
    fn drafts_round_trip_and_a_bad_file_is_refused_whole() {
        let drafts = vec![draft(7, "Ana, about the plan"), draft(9, "")];
        assert_eq!(decode(&encode(&drafts)), Ok(drafts));
        assert!(decode(b"not json").is_err());
        assert!(
            decode(br#"{"version":2,"drafts":[]}"#).is_err(),
            "another version"
        );
        assert!(
            decode(
                br#"{"version":1,"drafts":[{"thread":1,"text":"a","mentions":[[0]],"parts":[]}]}"#
            )
            .is_err(),
            "one bad entry"
        );
    }

    #[test]
    fn the_file_is_written_owner_only_read_back_and_a_missing_one_is_empty() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE);
        assert_eq!(read(&path), Ok(Vec::new()), "no file, no drafts");
        let drafts = vec![draft(3, "hello")];
        write_atomically(&path, &encode(&drafts)).expect("written");
        assert_eq!(read(&path), Ok(drafts));
        assert_eq!(
            std::fs::metadata(&path)
                .expect("the file")
                .permissions()
                .mode()
                & 0o777,
            0o600,
            "owner-only (T85)"
        );
        std::fs::create_dir(dir.path().join("dir.json")).expect("a directory");
        assert!(
            read(&dir.path().join("dir.json")).is_err(),
            "not a regular file"
        );
    }

    /// Restored at start, then saved once for a burst of changes, at most every 250 ms, through
    /// the writer; a file that does not read saves nothing and says so.
    #[test]
    fn drafts_are_restored_and_a_burst_of_changes_is_saved_once() {
        use lince_boards::threads::drafts::Draft;
        use lince_content::harness::{StageDouble, headless_content};
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE);
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().expect("fonts"))
            .expect("content");
        let mut d = StageDouble::new(c, block, [800.0, 480.0]);
        crate::boards::install(d.w(), 0);
        let writer = Writer::spawn(path.clone(), Box::new(|| {})).expect("the writer");
        keep(d.w(), Ok(vec![draft(5, "kept")]), Some(writer));
        let b = d.w().ext::<crate::boards::Installed>().expect("installed");
        assert_eq!(&*b.boards.drafts().get(5).text, "kept", "restored");
        d.pump();
        assert!(!path.exists(), "the restored drafts need no saving");
        for text in ["a", "ab", "abc"] {
            b.boards
                .drafts()
                .put(
                    d.w(),
                    6,
                    Draft {
                        text: Arc::from(text),
                        ..Draft::default()
                    },
                )
                .expect("kept");
        }
        d.pump();
        b.boards
            .drafts()
            .put(
                d.w(),
                6,
                Draft {
                    text: Arc::from("abcd"),
                    ..Draft::default()
                },
            )
            .expect("kept");
        d.pump();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let saved = loop {
            d.pump();
            if let Ok(s) = read(&path)
                && s.iter().any(|x| x.thread == 6 && &*x.text == "abcd")
            {
                break s;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "saved within the period"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!(
            saved.iter().map(|x| x.thread).collect::<Vec<_>>(),
            [5, 6],
            "both threads' drafts, by thread"
        );
        std::fs::write(&path, b"broken").expect("broken");
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().expect("fonts"))
            .expect("content");
        let mut d = StageDouble::new(c, block, [800.0, 480.0]);
        crate::boards::install(d.w(), 0);
        let notices = d.w().notices.len();
        keep(
            d.w(),
            read(&path),
            Some(Writer::spawn(path.clone(), Box::new(|| {})).expect("the writer")),
        );
        assert_eq!(d.w().notices.len(), notices + 1, "said once");
        let b = d.w().ext::<crate::boards::Installed>().expect("installed");
        b.boards
            .drafts()
            .put(
                d.w(),
                8,
                Draft {
                    text: Arc::from("new"),
                    ..Draft::default()
                },
            )
            .expect("kept");
        for _ in 0..20 {
            d.pump();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            std::fs::read(&path).expect("the file"),
            b"broken",
            "kept untouched"
        );
    }
}
