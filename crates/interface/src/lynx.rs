use lince_components::lynx::{Action, Lynx};
use lince_content::{
    image::ImageFit,
    media::MediaSource,
    reactive::RtExt,
    rows::{NodeIdx, NodeKind},
    style::{LayoutStyle, Sizing, Visual, rgba},
    text::keys::keysym,
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_wire::{
    Wake,
    media::{self, Layout, MediaClock, PixelFormat, StreamWriter},
};
use std::{
    rc::Rc,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

const EDGE: u32 = 512;
const PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 60);
pub const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: "lynx",
    name: "Lynx",
    description: "Watch a low-poly lynx walk, swat, jump and rest. Switch between White, Ice and Black.",
    size: [560., 538.],
    group: lince_workspace::model::StoreGroup::Sands,
};

fn animate(mut writer: StreamWriter, input: mpsc::Receiver<Action>, wake: Arc<Wake>) {
    let mut lynx = Lynx::default();
    let mut last = None;
    let mut dirty = true;
    writer.clock().play(lince_wire::now_ns(), 0);
    loop {
        wake.arm();
        if writer.consumer_gone() {
            break;
        }
        for action in input.try_iter() {
            lynx.act(action);
            dirty = true;
            if lynx.paused() || action == Action::Pause {
                last = None;
            }
        }
        let mut wait = None;
        if !writer.shown() {
            if writer.resting() && writer.has_memory() {
                writer.surrender();
            }
            last = None;
            dirty = true;
        } else if dirty || !lynx.paused() {
            let now = Instant::now();
            if let Some(deadline) = last.map(|t: Instant| t + PERIOD).filter(|&t| t > now) {
                wait = Some(deadline - now);
            } else if let Some(mut memory) = writer.take() {
                if let Some(t) = last {
                    lynx.advance(now.duration_since(t));
                }
                lynx.draw(EDGE as usize, memory.bytes_mut());
                writer.publish(memory, writer.clock().at(lince_wire::now_ns()), None);
                last = Some(now);
                dirty = false;
                if !lynx.paused() {
                    wait = Some(PERIOD.saturating_sub(now.elapsed()));
                }
            }
        }
        if let Some(delay) = wait {
            thread::park_timeout(delay);
        } else {
            thread::park();
        }
        wake.disarm();
    }
}

fn build(w: &mut World, _: ItemId, root: NodeIdx) {
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .pad(look::CASTLE_PAD)
            .gap(look::CASTLE_GAP)
            .clip(),
        look::sand_visual(),
    );
    let wake = Wake::parked();
    let notify = wake.clone();
    let (tx, rx) = mpsc::sync_channel(32);
    let input = Mutex::new(Some(rx));
    let video = MediaSource::new([EDGE; 2], move || {
        let rx = input.lock().ok()?.take()?;
        let wake = wake.clone();
        let (mut writer, source) = media::stream(Arc::new(MediaClock::new()), wake.clone());
        writer.configure(Layout::new(EDGE, EDGE, PixelFormat::Rgba8)?);
        thread::Builder::new()
            .name("lynx".into())
            .spawn(move || animate(writer, rx, wake))
            .ok()?;
        Some(source)
    })
    .transparent();
    let picture = w.media(
        frame,
        LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.)),
        Visual {
            fill: rgba(106, 124, 137, 255),
            radius: look::RADIUS,
            ..Visual::NONE
        },
        &video,
        ImageFit::Contain,
    );
    let paused = w.signal(false);
    let send = Rc::new(move |w: &mut World, action| {
        if tx.try_send(action).is_ok() {
            notify.notify();
            match action {
                Action::Pause => {
                    let was_paused = w.get(paused);
                    w.set(paused, !was_paused);
                }
                Action::Left | Action::Right | Action::Style => {}
                _ => w.set(paused, false),
            }
        }
    });
    let swipe = send.clone();
    look::make_button(
        w,
        picture,
        Some("Lynx. Swat with a front paw".into()),
        move |w| swipe(w, Action::Swat),
    );
    let turn = send.clone();
    w.rows.handlers.entry(picture).or_default().wheel = Some(Rc::new(move |w, _, [x, y]| {
        let by = if x.abs() > y.abs() { x } else { y };
        if by != 0. {
            turn(w, if by > 0. { Action::Right } else { Action::Left });
        }
    }));
    let keys = send.clone();
    look::on_key(w, picture, move |w, _, key, _| {
        let action = match key {
            keysym::LEFT => Action::Left,
            keysym::RIGHT => Action::Right,
            keysym::SPACE => Action::Pause,
            keysym::UP => Action::Jump,
            _ => return false,
        };
        keys(w, action);
        true
    });
    let row = look::wrap_row(w, frame);
    let pause = send.clone();
    look::bound_button(
        w,
        row,
        "Pause or resume the lynx",
        move |w| {
            if w.get(paused) {
                "Resume".into()
            } else {
                "Pause".into()
            }
        },
        move |w| pause(w, Action::Pause),
    );
    for (caption, name, action) in [
        ("↶", "Turn left", Action::Left),
        ("↷", "Turn right", Action::Right),
        ("Walk", "Walk", Action::Walk),
        ("Swat", "Swat", Action::Swat),
        ("Jump", "Jump", Action::Jump),
        ("Rest", "Lie down or get up", Action::Rest),
        ("Sequence", "Play the sequence", Action::Play),
        ("Style", "Cycle through White, Ice and Black", Action::Style),
    ] {
        let play = send.clone();
        let b = look::named_button(w, row, caption, name, move |w| play(w, action));
        look::tip(w, b, name, false);
    }
}

pub fn declare(w: &mut World, item: ItemId, title: &str) {
    w.add_item(item, title, Rc::new(build));
}
