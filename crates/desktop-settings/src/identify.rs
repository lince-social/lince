//! "Identify displays": every connected display shows its number and its name for a few seconds,
//! so the user can tell which row of the editor is which screen.
//!
//! Ordinary content, and no display host is asked anything: one small element per display, made
//! in the workspace that display shows, pinned at the top centre of its screen, above the
//! canvas, taking no input, gone by itself [`SHOW_NS`] later or when "Identify displays" is
//! pressed again. A workspace two displays show at once places its pinned elements on the first
//! of them (stage DS-18): both labels then stand on that display, one under the other.
//!
//! The time is Content's timer (`World::after`): one wake when it runs out, nothing before.

use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, Pose, ScreenPin, Visible, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, TimerId, World};
use lince_controls::look::{self, BODY, INK, MUTED};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The elements' stored title.
pub const TITLE: &str = "Display identification";
/// A label's box as declared; its height follows its two lines.
pub const SIZE: [f32; 2] = [320.0, 72.0];
/// From the top of the usable rectangle to the first label, and from one label to the next where
/// two displays show the same workspace.
pub const TOP: f32 = 32.0;
/// How long the labels stay.
pub const SHOW_NS: u64 = 5_000_000_000;
/// The size of a label's first line: the display's number and name.
const NAME_SIZE: f32 = 24.0;

/// A connected display as its label says it.
#[derive(Clone, Debug, PartialEq)]
pub struct Identified {
    /// Counted from 1, in the order the display host names its displays.
    pub number: usize,
    pub name: Arc<str>,
    /// Device px.
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u32,
    pub scale: f32,
    /// The Stage workspace the display shows now.
    pub workspace: u8,
}

impl Identified {
    /// "1 · eDP-1".
    pub fn heading(&self) -> String {
        format!("{} · {}", self.number, self.name)
    }

    /// "1366 × 768 at 60.059 Hz · scale 1×".
    pub fn detail(&self) -> String {
        format!(
            "{} × {} at {}.{:03} Hz · scale {}×",
            self.width,
            self.height,
            self.refresh_mhz / 1000,
            self.refresh_mhz % 1000,
            self.scale
        )
    }
}

/// What the labels keep apart from their rows.
#[derive(Default)]
pub struct State {
    /// The labels shown now, each with its workspace.
    shown: RefCell<Vec<(ItemId, u8)>>,
    /// Closed labels' ids, each with the turn it closed in and its workspace: the next label in
    /// the same workspace takes one (the Stage never recycles a placement's row).
    free: RefCell<Vec<(ItemId, u64, u8)>>,
    /// The time that closes them.
    timer: Cell<Option<TimerId>>,
}

impl State {
    /// How many labels show now.
    pub fn count(&self) -> usize {
        self.shown.borrow().len()
    }
}

/// Shows a label on each of `displays` for [`SHOW_NS`]; labels shown already are replaced.
pub fn show(w: &mut World, st: &Rc<State>, displays: &[Identified]) {
    close(w, st);
    let now = w.now_ns;
    let mut shown: Vec<(ItemId, u8)> = Vec::with_capacity(displays.len());
    for d in displays {
        let kept = {
            let mut free = st.free.borrow_mut();
            free.iter()
                .position(|(_, at, ws)| *at != now && *ws == d.workspace)
                .map(|i| free.swap_remove(i).0)
        };
        let item = match kept {
            Some(item) => item,
            None => w
                .alloc_item()
                .unwrap_or_else(lince_controls::screen::next_item),
        };
        let before = shown.iter().filter(|(_, ws)| *ws == d.workspace).count();
        let pin = ScreenPin {
            anchor: [0.5, 0.0],
            offset: [0.0, TOP + before as f32 * (SIZE[1] + TOP)],
            scale: 1.0,
        };
        w.declare(
            item,
            TITLE,
            label(d.clone()),
            DeclareAt {
                workspace: d.workspace,
                pose: Pose::flat(0.0, 0.0),
                size: SIZE,
                layer: layer::TUTORIAL,
            },
        );
        w.pin(item, Some(pin));
        w.set_visible(item, Visible::Shown(true));
        w.build_item(item);
        shown.push((item, d.workspace));
    }
    if shown.is_empty() {
        return;
    }
    *st.shown.borrow_mut() = shown;
    let s = st.clone();
    let id = w.after(SHOW_NS, move |w| {
        s.timer.set(None);
        close(w, &s);
    });
    st.timer.set(Some(id));
}

/// Takes the labels away now: their rows go, their ids serve the next ones.
pub fn close(w: &mut World, st: &State) {
    if let Some(t) = st.timer.take() {
        w.cancel_timer(t);
    }
    let shown = st.shown.take();
    let now = w.now_ns;
    for (item, workspace) in shown {
        w.dismiss(item);
        w.remove_item(item);
        st.free.borrow_mut().push((item, now, workspace));
    }
}

/// A label's builder: a card with the display's number and name, and its mode and scale under
/// them. It takes no press: what is under it stays reachable.
fn label(d: Identified) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
        );
        let card = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .pad(12.0)
                .gap(4.0)
                .align(Align::Centre, Align::Centre),
            look::floating_visual(),
        );
        let heading = d.heading();
        let name = w.label(
            card,
            LayoutStyle::default(),
            look::text(NAME_SIZE, INK),
            &heading,
        );
        let detail = w.label(
            card,
            LayoutStyle::default(),
            look::text(BODY, MUTED),
            &d.detail(),
        );
        w.semantics(
            card,
            Semantics {
                role: Role::Group,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        w.semantics(
            name,
            Semantics {
                role: Role::Label,
                name: Some(heading.as_str().into()),
                live: Some(Live::Polite),
                ..Default::default()
            },
        );
        w.semantics(
            detail,
            Semantics {
                role: Role::Label,
                ..Default::default()
            },
        );
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_says_the_number_the_name_the_mode_and_the_scale() {
        let d = Identified {
            number: 2,
            name: Arc::from("HDMI-A-1"),
            width: 1920,
            height: 1080,
            refresh_mhz: 59_940,
            scale: 1.5,
            workspace: 3,
        };
        assert_eq!(d.heading(), "2 · HDMI-A-1");
        assert_eq!(d.detail(), "1920 × 1080 at 59.940 Hz · scale 1.5×");
    }
}
