//! Receive the real coordinator messages without launching a service,
//! training a model, or calling a provider from a coverage test.
use super::*;
use crate::driver::geist::studio::Studio;

pub(crate) fn state(w: &World, item: ItemId) -> (u64, bool, Arc<str>) {
    let active = w.ext::<Studios>().unwrap().0.borrow()[&item].upgrade().unwrap();
    let p = &active.panel;
    (w.peek(p.generation).unwrap(), w.peek(p.busy).unwrap(), w.peek(p.status).unwrap())
}

pub(crate) struct Inbox {
    studio: Studio,
    panel: Rc<Mounted>,
    rx: mpsc::Receiver<Request>,
}

impl Inbox {
    pub(crate) fn new(w: &mut World, root: NodeIdx, path: std::path::PathBuf) -> Self {
        let (tx, rx) = mpsc::sync_channel(2);
        let panel = Panel {
            tx, control: Rc::new(Control(RefCell::new(None))),
            tools: w.signal(false), status: w.signal(Arc::from("")),
            busy: w.signal(false), generation: w.signal(0), interruptible: w.signal(false),
        }.mount(w, root);
        Self { studio: Studio::new(path, None), panel, rx }
    }

    pub(crate) fn empty(&self) -> bool {
        matches!(self.rx.try_recv(), Err(mpsc::TryRecvError::Empty))
    }

    pub(crate) fn receive(&mut self, w: &mut World, generation: u64, expected: &Value, execute: bool)
        -> Option<String>
    {
        let (action, stop, ticket) = self.rx.try_recv().unwrap();
        assert_eq!(ticket, generation);
        let p = &self.panel.panel;
        assert_eq!(w.peek(p.generation), Some(ticket));
        assert_eq!(w.peek(p.busy), Some(true));
        assert_eq!(w.peek(p.tools), Some(matches!(action, Action::Control(_))));
        assert!(!stop.cancel.is_cancelled());
        assert_eq!(serde_json::to_value(&action).unwrap(), *expected);
        assert!(self.empty());
        let result = execute.then(|| {
            let result = self.studio.act(action, &stop).unwrap_or_else(|e| panic!("{expected}: {e}"));
            assert!(!result.is_empty());
            nucleus::json::sha256_hex(&result).unwrap()
        });
        p.control.0.borrow_mut().take();
        w.set(p.busy, false);
        result
    }
}
