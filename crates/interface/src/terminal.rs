//! A Terminal from the store (P-92; the old `terminal.rs`, "Open shell"): the store's kind
//! `terminal`, a saved placement like any other the store adds, showing the user's shell in a
//! session of its own.
//!
//! - **Added from the store** ("Terminal" among the Sands) and **restored with the scene**: the
//!   placement is saved; what ran in it is not — as the old Terminal, the shell starts when its
//!   "Open shell" is pressed.
//! - **Each Terminal has its own session** ([`open`]: a key per declaration), so two Terminals
//!   are two shells. The session starts the user's shell with its start-up files
//!   ([`command`]: `None`); the measured run's terminal (`window --terminal`, session
//!   [`MEASURED`]) keeps its bare shell so runs compare.
//! - **Removing a Terminal ends its shell** ([`close_removed`], from the removal's carry-out).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lince_components::terminal::{SessionStore, TerminalDef};
use lince_content::vocab::ItemId;

/// The saved scene's native kind.
pub const KIND: &str = "terminal";
/// The session of the measured run's terminal.
pub const MEASURED: &str = "shell";
/// A Terminal's grid and its size on the canvas (logical px): 100 × 30 cells of the monospace
/// face at 14 px, as the measured run's.
pub const COLS: u16 = 100;
pub const ROWS: u16 = 30;
/// The old Terminal Castle's 820 × 540.
pub const SIZE: [f32; 2] = [820.0, 540.0];

/// The store's entry.
pub const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: KIND,
    name: "Terminal",
    description: "Open shell: your shell in a terminal on the canvas.",
    size: SIZE,
    group: lince_workspace::model::StoreGroup::Sands,
};

thread_local! {
    /// The session of each Terminal declared on this (the Content) thread, by its item.
    static OPENED: RefCell<HashMap<ItemId, Arc<str>>> = RefCell::new(HashMap::new());
}

/// The definition of the Terminal shown by `item`: a session of its own, never shared with
/// another Terminal (declared again, an item gets a new one and the old one ends when its item
/// was removed).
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

/// What session `key` runs: the user's shell itself for a Terminal from the store (`None`), the
/// measured run's bare shell (`measured`) for its own terminal.
pub fn command(key: &str, measured: &str) -> Option<String> {
    (key == MEASURED).then(|| measured.to_string())
}

/// The removed `items` that were Terminals: their sessions end, and with them their shells.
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
