//! Immutable readings of this session's electronics. A selection change, a new
//! result or a bench edit does not require re-reading the hierarchy or copper.
//! A preview still reads its own candidate bytes, never the current snapshot.

use std::cell::{OnceCell, RefCell};
use std::sync::Arc;

use lince_ecad::kicad::{board::BoardFile, circuit::ProjectSheet};

use super::Session;

const PREFIX: &str = "electronics/";
type Reading<T> = Result<Arc<T>, String>;

#[derive(Default)]
pub(super) struct Drawings {
    sheet: OnceCell<Reading<ProjectSheet>>,
    // Bound retention to the most recently inspected board even in a large assembly.
    board: RefCell<Option<(String, Reading<BoardFile>)>>,
}

fn sheet_input(path: &str) -> bool {
    path.ends_with(".kicad_sch") || path.ends_with(".kicad_pro")
}

impl Drawings {
    pub(super) fn changed(&mut self, path: &str) {
        if !path.starts_with(PREFIX) {
            return;
        }
        if sheet_input(path) {
            self.sheet.take();
        }
        let board = self.board.get_mut();
        if board.as_ref().is_some_and(|(current, _)| current == path) {
            *board = None;
        }
    }
}

impl Session {
    /// The flattened hierarchy of the current project. The file set determines
    /// the root, so even a newly added sheet must invalidate this reading.
    pub fn project_sheet(&self) -> Result<&Arc<ProjectSheet>, String> {
        self.drawings
            .sheet
            .get_or_init(|| {
                let files = self
                    .sources()
                    .iter()
                    .filter_map(|(path, staged)| {
                        let name = path.strip_prefix(PREFIX)?;
                        sheet_input(name).then(|| (name.to_owned(), staged.bytes.clone()))
                    })
                    .collect();
                ProjectSheet::read(&files).map(Arc::new)
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// A board by full member path. The parsed file uses its project-relative
    /// name as required by KiCad. An editor can keep the old reading for comparison.
    pub fn board_file(&self, path: &str) -> Reading<BoardFile> {
        let name = path
            .strip_prefix(PREFIX)
            .filter(|n| n.ends_with(".kicad_pcb"))
            .ok_or_else(|| format!("{path} is not a board member"))?;
        let mut slot = self.drawings.board.borrow_mut();
        if let Some((current, result)) = &*slot
            && current == path
        {
            return result.clone();
        }
        let bytes = self
            .bytes_of(path)
            .ok_or_else(|| format!("{path} is missing"))?;
        let result = BoardFile::parse(name, bytes).map(Arc::new);
        *slot = Some((path.to_owned(), result.clone()));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Role, Seed, Staged};

    #[test]
    fn sheet_bindings_follow_the_current_root_after_repairs_and_removal() {
        use crate::bindings::{self, Binding};
        const SHEET: &str = "electronics/a.kicad_sch";
        let (mut session, _) = Session::new_project("a", Seed::Sheet).unwrap();
        let sheet = session.project_sheet().unwrap().clone();
        let root = sheet.at("/").unwrap().uuid();
        let mut binding = Binding::new("head-test", "sense");
        binding.sheet_path = Some(format!("/{root}/instance"));
        binding.symbol_uuid = Some("symbol".into());
        binding.pin = Some("2".into());
        let member = |bytes| Staged::new(bytes, Role::Source);
        session.put_staged(bindings::ONE_PATH, member(binding.write()));
        let pin = |s: &Session| {
            bindings::for_sheet(s)
                .unwrap()
                .get("head-test", "sense")
                .unwrap()
                .sheet_pin()
                .unwrap()
        };
        assert_eq!(pin(&session).path, "/instance");
        session.put_staged("mechanical/opening.json", member(b"{}".to_vec()));
        assert_eq!(pin(&session).path, "/instance");
        assert!(Arc::ptr_eq(&sheet, session.project_sheet().unwrap()));
        binding.pin = Some("1".into());
        session.put_staged(bindings::ONE_PATH, member(binding.write()));
        assert_eq!(pin(&session).number, "1");
        let source = session.drop_staged(SHEET).unwrap();
        assert_eq!(pin(&session).path, format!("/{root}/instance"));
        session.put_staged(SHEET, source);
        assert_eq!(pin(&session).path, "/instance");
        assert!(!Arc::ptr_eq(&sheet, session.project_sheet().unwrap()));
        assert_eq!(
            session.bytes_of(bindings::ONE_PATH).unwrap(),
            binding.write().as_slice()
        );
    }

    #[test]
    fn drawings_follow_members_even_across_removal_and_failed_reads() {
        const BOARD: &str = "electronics/a.kicad_pcb";
        const SHEET: &str = "electronics/a.kicad_sch";
        let pcb = include_bytes!("../../../ecad/tests/fixtures/turned.kicad_pcb");
        let member = |bytes: &[u8]| Staged::new(bytes.to_vec(), Role::Source);
        let (mut session, _) = Session::new_project("a", Seed::Sheet).unwrap();
        let sheet = session.project_sheet().unwrap().clone();
        assert!(session.board_file(BOARD).is_err());
        session.put_staged(BOARD, member(pcb));
        let board = session.board_file(BOARD).unwrap();
        session.put_staged("notes/readme.txt", member(b"notes"));
        assert!(Arc::ptr_eq(&sheet, session.project_sheet().unwrap()));
        assert!(Arc::ptr_eq(&board, &session.board_file(BOARD).unwrap()));
        let source = session.drop_staged(SHEET).unwrap();
        assert!(session.project_sheet().is_err());
        session.put_staged(SHEET, source);
        let restored = session.project_sheet().unwrap();
        assert!(!Arc::ptr_eq(&sheet, restored));
        assert_eq!(restored.root(), sheet.root());
        session.put_staged("electronics/b.kicad_pro", member(b"{}"));
        assert!(session.project_sheet().is_err());
        assert!(Arc::ptr_eq(&board, &session.board_file(BOARD).unwrap()));
        session.put_staged(BOARD, member(b"broken"));
        assert!(session.board_file(BOARD).is_err());
        session.put_staged(BOARD, member(pcb));
        assert!(!Arc::ptr_eq(&board, &session.board_file(BOARD).unwrap()));
        session.drop_staged(BOARD).unwrap();
        assert!(session.board_file(BOARD).is_err());
    }
}
