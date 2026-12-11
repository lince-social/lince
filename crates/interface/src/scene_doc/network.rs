//! Live document sessions for the Showoff inspector. Only the editor controls
//! publish operations. Pointer samples and the choice of view never touch the journal.
mod client;
mod host;
mod panel;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use engine::wire::{DocumentConnection, PeerAddr, Wire};
use lince_content::{
    jobs::Poster,
    reactive::{RtExt, Signal},
    world::World,
};
use lince_journal::model::share::{
    Answer, Ask, Interest, Next, Others, Peer, Presence, Publisher, Role, Token, Viewpoint,
    presence::{DELAY, HEARTBEAT, MAX_DATAGRAM, MIN_INTERVAL, apparent},
};
use lince_scene::{
    Pid,
    doc::{Document, Pose},
    ids::SlotId,
};
use tokio::sync::mpsc;

#[derive(Clone, Default)]
pub(crate) struct Backend(Arc<OnceLock<(tokio::runtime::Handle, Cell)>>);

#[derive(Clone)]
struct Cell {
    engine: Arc<engine::Engine>,
    wire: cell::WireSlot,
    fiote: Option<Arc<cell::fiote::Host>>,
}

impl Backend {
    pub(crate) fn engine(&self) -> Option<Arc<engine::Engine>> {
        self.0.get().map(|(_, c)| c.engine.clone())
    }
    pub(crate) fn wire(&self) -> Option<cell::WireSlot> {
        self.0.get().map(|(_, c)| c.wire.clone())
    }
    pub(crate) fn runtime(&self) -> Option<tokio::runtime::Handle> {
        self.0.get().map(|(h, _)| h.clone())
    }
    pub(crate) fn provider(&self) -> Result<(tokio::runtime::Handle, Arc<cell::fiote::Host>)> {
        let (handle, cell) = self.0.get().ok_or("Waiting for the Cell to open")?;
        Ok((
            handle.clone(),
            cell.fiote
                .clone()
                .ok_or("Fiote is unavailable in this session")?,
        ))
    }

    pub(crate) fn attach(&self, handle: tokio::runtime::Handle, cell: &cell::CellRuntime) {
        let _ = self.0.set((
            handle,
            Cell {
                engine: cell.engine.clone(),
                wire: cell.wire.clone(),
                fiote: cell.fiote.clone(),
            },
        ));
    }
}

pub(crate) fn install(w: &mut World, backend: Backend, dir: &Path) {
    crate::driver::furnish_room::live::install(w, backend.clone(), dir);
    panel::install(w, backend, dir.join("shared-model-documents"));
}

type Result<T> = std::result::Result<T, String>;

fn message(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn milliseconds(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

enum Start {
    Create { visitors: bool },
    Host(String),
    Join(String),
}

enum Action {
    Invite(Option<String>),
    SetRole(String, Option<Role>),
    Revoke,
    Move(usize, usize),
    Cursor(Option<[f32; 2]>),
    View,
    Disconnect,
    Reconnect,
    Stop,
}

/// The host sends no placement ids outside the checked projection. Only the
/// two assembly occurrences are interactive in the B45 workload.
fn brackets(doc: &Document) -> Result<[SlotId; 2]> {
    let mut slots = doc.placements.iter().filter_map(|(id, p)| {
        let def = doc.definitions.get(&p.definition)?;
        (&*def.name == "Bracket assembly").then_some(*id)
    });
    match (slots.next(), slots.next(), slots.next()) {
        (Some(a), Some(b), None) => Ok([a, b]),
        _ => Err("Expected two bracket assemblies".into()),
    }
}

fn positions(doc: &Document, ids: [SlotId; 2]) -> String {
    let [x, y] = ids.map(|id| doc.placements.get(&id).map(|p| p.pose.metres()[0]));
    match (x, y) {
        (Some(a), Some(b)) => format!("Assembly 1 X {a:.3} m · assembly 2 X {b:.3} m"),
        _ => "An assembly has been removed".into(),
    }
}

#[derive(Clone)]
struct Ui {
    poster: Poster,
    notice: Signal<Arc<str>>,
    document: Signal<Arc<str>>,
    pointers: Signal<Arc<str>>,
    markers: Signal<Vec<(u16, [f32; 2])>>,
    workspace: Signal<Arc<str>>,
    ticket: Signal<Arc<str>>,
}

impl Ui {
    fn put(&self, slot: Signal<Arc<str>>, label: impl Into<Arc<str>>) {
        let label = label.into();
        self.poster.post(move |w| {
            if w.peek(slot).is_some() {
                w.set(slot, label);
            }
        });
    }

    fn clear_pointers(&self) {
        self.put(self.pointers, "");
        let markers = self.markers;
        self.poster.post(move |w| {
            if w.peek(markers).is_some() {
                w.set(markers, Vec::new());
            }
        });
    }

    fn say(&self, text: impl Into<Arc<str>>) {
        self.put(self.notice, text);
    }
}

/// Keep only a bounded interpolation history. Use a frame cadence while a
/// sample interpolates and the heartbeat cadence once the pointer is still.
#[derive(Default)]
struct Pointers {
    publisher: Publisher,
    desired: Option<Presence>,
    others: Others,
    local_view: bool,
    changed_until: u64,
    last_text: String,
}

impl Pointers {
    fn action(&mut self, action: Action, ids: [SlotId; 2]) {
        match action {
            Action::Cursor(point) => {
                self.desired = point.and_then(|[x, y]| {
                    Presence::cursor(Some(ids[0]), [f64::from(x), 0., 1. - f64::from(y)])
                        .map(|p| p.selecting(Some(ids[0])))
                });
            }
            Action::View => self.local_view = !self.local_view,
            _ => {}
        }
    }

    fn packet(&mut self, now: u64) -> Option<Vec<u8>> {
        match self.desired {
            Some(p) => self.publisher.publish(p, now),
            None => self.publisher.bye(),
        }
    }

    fn receive(&mut self, bytes: &[u8], now: u64) {
        if bytes.len() < MAX_DATAGRAM && self.others.receive(bytes, now) {
            self.changed_until = now + DELAY + MIN_INTERVAL;
        }
    }

    fn wake(&self, now: u64) -> Duration {
        Duration::from_millis(
            if self.changed_until > now || self.desired != self.publisher.shared() {
                MIN_INTERVAL
            } else {
                HEARTBEAT
            },
        )
    }

    fn display(&mut self, ui: &Ui, doc: &Document, ids: [SlotId; 2], now: u64) {
        self.others.expire(now);
        let view = Viewpoint {
            frame: self.local_view.then_some(ids[1]),
            eye: Pose::IDENTITY,
        };
        let mut text = format!(
            "{} · {} other pointers",
            if self.local_view {
                "In assembly 2"
            } else {
                "In root frame"
            },
            self.others.len()
        );
        let mut markers = Vec::new();
        for seen in self.others.seen(now) {
            if let Some([x, y, z]) = apparent(doc, seen.frame, seen.metres, &view) {
                markers.push((seen.handle, [x as f32, z as f32]));
                text.push_str(&format!("\n#{} at ({x:.3}, {y:.3}, {z:.3}) m", seen.handle));
            }
        }
        if text != self.last_text {
            self.last_text.clone_from(&text);
            ui.put(ui.pointers, text);
            let signal = ui.markers;
            ui.poster.post(move |w| {
                if w.peek(signal).is_some() {
                    w.set(signal, markers);
                }
            });
        }
    }
}

async fn run(
    start: Start,
    cell: Cell,
    data: PathBuf,
    ui: Ui,
    actions: mpsc::Receiver<Action>,
) -> Result<()> {
    let wire = cell
        .wire
        .read()
        .await
        .clone()
        .ok_or("Start the Cell network first")?;
    match start {
        Start::Join(ticket) => client::run(wire, ticket, ui, actions).await,
        _ => host::run(cell, wire, start, data, ui, actions).await,
    }
}
