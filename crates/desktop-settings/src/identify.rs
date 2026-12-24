use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, Pose, ScreenPin, Visible, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, TimerId, World};
use lince_controls::look::{self, BODY, INK, MUTED};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const TITLE: &str = "Display identification";
pub const SIZE: [f32; 2] = [320.0, 72.0];
pub const TOP: f32 = 32.0;
pub const SHOW_NS: u64 = 5_000_000_000;
const NAME_SIZE: f32 = 24.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Identified {
    pub number: usize,
    pub name: Arc<str>,
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u32,
    pub scale: f32,
    pub workspace: u8,
}

impl Identified {
    pub fn heading(&self) -> String {
        format!("{} · {}", self.number, self.name)
    }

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

#[derive(Default)]
pub struct State {
    shown: RefCell<Vec<(ItemId, u8)>>,
    free: RefCell<Vec<(ItemId, u64, u8)>>,
    timer: Cell<Option<TimerId>>,
}

impl State {
    pub fn count(&self) -> usize {
        self.shown.borrow().len()
    }
}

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
