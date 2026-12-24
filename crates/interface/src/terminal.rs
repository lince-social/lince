use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lince_components::terminal::{SessionStore, TerminalDef};
use lince_content::vocab::ItemId;

pub const KIND: &str = "terminal";
pub const MEASURED: &str = "shell";
pub const COLS: u16 = 100;
pub const ROWS: u16 = 30;
pub const SIZE: [f32; 2] = [820.0, 540.0];

pub const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: KIND,
    name: "Terminal",
    description: "Open shell: your shell in a terminal on the canvas.",
    size: SIZE,
    group: lince_workspace::model::StoreGroup::Sands,
};

thread_local! {
    static OPENED: RefCell<HashMap<ItemId, Arc<str>>> = RefCell::new(HashMap::new());
}

pub fn open(item: ItemId) -> TerminalDef {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let session: Arc<str> = Arc::from(format!("terminal-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
    OPENED.with(|o| o.borrow_mut().insert(item, session.clone()));
    TerminalDef {
        session,
        cols: COLS,
        rows: ROWS,
        face: crate::window::MONO_FACE,
        size: 15.0,
    }
}

pub fn command(key: &str, measured: &str) -> Option<String> {
    (key == MEASURED).then(|| measured.to_string())
}

pub fn close_removed(sessions: &SessionStore, items: &[ItemId]) {
    let closed: Vec<Arc<str>> = OPENED.with(|o| {
        let mut opened = o.borrow_mut();
        items
            .iter()
            .filter_map(|item| opened.remove(item))
            .collect()
    });
    for key in closed {
        sessions.close(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_terminal_has_a_session_of_its_own_and_only_the_measured_one_runs_the_bare_shell() {
        let (a, b) = (open(7), open(8));
        assert_ne!(a.session, b.session);
        assert_eq!((a.cols, a.rows), (COLS, ROWS));
        assert_eq!(command(&a.session, "exec bash"), None);
        assert_eq!(command(MEASURED, "exec bash").as_deref(), Some("exec bash"));
        let sessions = SessionStore::default();
        close_removed(&sessions, &[7, 9]);
        assert!(OPENED.with(|o| !o.borrow().contains_key(&7) && o.borrow().contains_key(&8)));
    }
}
