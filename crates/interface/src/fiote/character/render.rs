//! A palette has one clock and pose across all placements. With no visible consumer we retain
//! just its playhead and posture, releasing granted buffers and rendering scratch space.
use super::{
    model::{Model, Pose},
    raster::Raster,
};
use glam::{Mat4, Quat, Vec3};
use lince_content::{jobs::Poster, reactive::RtExt};
use lince_fiote_castle::character::{Appearance, Character, Palette, behavior::Behavior};
use lince_wire::media::{Layout, PixelFormat, StreamWriter};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Playback {
    behavior: Behavior,
    time: f32,
    pose: Vec<Pose>,
    previous: Vec<Pose>,
    fade: f32,
}
#[derive(Default)]
struct Buffers {
    raster: Raster,
    world: Vec<Mat4>,
    prior_world: Vec<Mat4>,
    skin: Vec<Mat4>,
    motion: Vec<f32>,
}
struct View {
    writer: StreamWriter,
    still: Option<u32>,
}
impl std::ops::Deref for View {
    type Target = StreamWriter;
    fn deref(&self) -> &Self::Target {
        &self.writer
    }
}
impl std::ops::DerefMut for View {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.writer
    }
}
#[derive(Default)]
struct Group {
    writers: Vec<View>,
    play: Playback,
    buffers: Option<Buffers>,
    last: Option<Instant>,
    fallback: Option<(u32, Vec<u8>)>,
    edge: u32,
    last_seen: u64,
}
impl Group {
    fn desired(&mut self, animated: bool) -> Option<u32> {
        let mut edge = None;
        self.writers.retain(|w| !w.consumer_gone());
        for w in &mut self.writers {
            if w.shown() {
                let side = w.shown_size().map_or(128, |[x, y]| x.max(y)).clamp(
                    if animated { 128 } else { 64 },
                    if animated { 256 } else { 512 },
                );
                edge = Some(edge.map_or(side, |old: u32| old.max(side)));
            } else if w.resting() {
                w.still = None;
                if w.has_memory() {
                    w.surrender();
                }
            }
        }
        edge
    }
    fn render(&mut self, model: &Model, palette: Palette, edge: u32, now: Instant) {
        let b = self.buffers.get_or_insert_with(Default::default);
        let play = &mut self.play;
        let dt = self
            .last
            .map_or(0., |last| now.duration_since(last).as_secs_f32().min(0.25));
        let duration = model.duration(play.behavior.activity.clip());
        if play.behavior.tick(dt, duration) {
            play.time = 0.;
            play.previous.clone_from(&play.pose);
            play.fade = 0.;
        } else {
            play.time += dt;
        }
        let name = play.behavior.activity.clip();
        let elapsed = if play.behavior.activity.loops() {
            play.time.rem_euclid(model.duration(name).max(0.001))
        } else {
            play.time
        };
        model.sample(name, elapsed, &mut play.pose);
        if !play.previous.is_empty() {
            play.fade = (play.fade + dt / 0.18).min(1.);
            for (p, old) in play.pose.iter_mut().zip(&play.previous) {
                *p = old.mix(*p, play.fade);
            }
            if play.fade >= 1. {
                play.previous.clear();
            }
        }
        let root = Mat4::from_rotation_translation(
            Quat::from_rotation_y(play.behavior.yaw),
            Vec3::new(play.behavior.position.x, 0., play.behavior.position.y),
        );
        std::mem::swap(&mut b.prior_world, &mut b.world);
        model.matrices(&play.pose, root, &mut b.world, &mut b.skin);
        b.motion.resize(b.world.len(), 0.);
        for ((before, after), motion) in b.prior_world.iter().zip(&b.world).zip(&mut b.motion) {
            if dt > 0. {
                let (_, last_rot, last_pos) = before.to_scale_rotation_translation();
                let (_, rot, pos) = after.to_scale_rotation_translation();
                let strength = ((last_pos.distance(pos) * 4. + last_rot.angle_between(rot) * 0.25)
                    / dt)
                    .clamp(0., 1.);
                *motion += (strength - *motion) * (1. - (-dt.min(0.1) * 8.).exp());
            }
        }
        b.raster.paint(model, &b.skin, &b.motion, palette, edge);
        self.last = Some(now);
        self.edge = edge;
    }
}
#[derive(Default)]
pub(super) struct Scenes {
    groups: BTreeMap<(Palette, bool), Group>,
    model: Option<Model>,
    epoch: u64,
    failed: bool,
}
impl Scenes {
    pub fn add(&mut self, palette: Palette, animate: bool, mut writer: StreamWriter) {
        if let Some(layout) = Layout::new(128, 128, PixelFormat::Rgba8) {
            writer.configure(layout);
        }
        writer.clock().play(lince_wire::now_ns(), 0);
        self.groups
            .entry((palette, animate))
            .or_default()
            .writers
            .push(View {
                writer,
                still: None,
            });
    }
    pub fn draw(&mut self, poster: &Poster) -> Option<Duration> {
        self.epoch = self.epoch.wrapping_add(1);
        let mut deadline = None;
        let mut count = 0;
        for (&(palette, requested), group) in &mut self.groups {
            let Some(edge) = group.desired(requested) else {
                group.buffers = None;
                group.last = None;
                group.fallback = None;
                continue;
            };
            group.last_seen = self.epoch;
            let Some(layout) = Layout::new(edge, edge, PixelFormat::Rgba8) else {
                continue;
            };
            for writer in group.writers.iter_mut().filter(|w| w.shown()) {
                writer.configure(layout);
            }
            if requested {
                count += 1;
            }
            let ready = group.writers.iter().any(|w| w.shown() && w.has_memory());
            if !ready {
                continue;
            }
            if requested && self.model.is_none() && !self.failed {
                match Model::load() {
                    Ok(m) => self.model = Some(m),
                    Err(e) => {
                        self.failed = true;
                        poster.post(move |w| {
                            if let Some(c) = w.ext::<Character>() {
                                let mut p = w.peek(c.preferences).unwrap_or_default();
                                p.appearance = Appearance::Static;
                                w.set(c.preferences, p);
                                w.set(c.status, format!("Using the seated Fiote. {e}").into());
                            }
                        });
                    }
                }
            }
            let now = Instant::now();
            let animate = requested && count <= 16 && self.model.is_some();
            let pixels = if animate {
                group.fallback = None;
                let period = group.play.behavior.activity.frame_period();
                if let Some(next) = group
                    .last
                    .map(|t| t + period)
                    .filter(|&t| t > now && group.edge == edge)
                {
                    deadline = Some(deadline.map_or(next, |d: Instant| d.min(next)));
                    continue;
                }
                if let Some(model) = self.model.as_ref() {
                    group.render(model, palette, edge, now);
                }
                let Some(b) = group.buffers.as_ref() else {
                    continue;
                };
                let next = now + group.play.behavior.activity.frame_period();
                deadline = Some(deadline.map_or(next, |d| d.min(next)));
                &b.raster.pixels
            } else {
                group.buffers = None;
                group.last = None;
                if group.fallback.as_ref().is_none_or(|(e, _)| *e != edge) {
                    let Some(raster) = super::still(palette, edge) else {
                        continue;
                    };
                    group.fallback = Some((edge, raster));
                }
                &group.fallback.as_ref()?.1
            };
            for w in &mut group.writers {
                if !w.shown() {
                    continue;
                }
                // Static fallback is published once for each consumer and again after a resize.
                if !animate && w.still == Some(edge) {
                    continue;
                }
                if let Some(mut mem) = w.take() {
                    mem.bytes_mut()[..pixels.len()].copy_from_slice(pixels);
                    let pts = w.clock().at(lince_wire::now_ns());
                    w.publish(mem, pts, None);
                    w.still = (!animate).then_some(edge);
                }
            }
            group.edge = edge;
        }
        if count == 0 {
            self.model = None;
        }
        while self.groups.len() > 32 {
            let Some(key) = self
                .groups
                .iter()
                .filter(|(_, g)| g.writers.is_empty())
                .min_by_key(|(_, g)| g.last_seen)
                .map(|(p, _)| *p)
            else {
                break;
            };
            self.groups.remove(&key);
        }
        deadline.map(|d| d.saturating_duration_since(Instant::now()))
    }
}
