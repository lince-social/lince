use super::entries::{Band, Entry};
use super::geometry::{Cursor, Geometry, Mode, local_phase};
use crate::civil::{self, DAY, MINUTE, SECOND};
use crate::draw::polyline;
use lince_content::style::rgba;
use lince_content::vocab::ItemId;
use lince_content::world::{Stroke, World};
use lince_controls::look;
use lince_controls::theme::Token;
use std::f64::consts::TAU;

pub const FACE: u32 = look::faded(look::token(Token::SandBackground), 245);
pub const EVENTS: u32 = look::token(Token::ClockEvent);
pub const PRESENT: u32 = look::token(Token::ClockPresent);
pub const SECONDARY: u32 = look::token(Token::ClockMuted);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub face: u32,
    pub track: u32,
    pub events: u32,
    pub present: u32,
    pub secondary: u32,
    pub band: f32,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            face: rgba(246, 247, 250, 245),
            track: rgba(120, 128, 140, 255),
            events: rgba(14, 100, 86, 255),
            present: rgba(200, 64, 48, 255),
            secondary: rgba(84, 90, 104, 255),
            band: 4.0,
        }
    }
}

impl Look {
    pub fn themed(w: &mut World, item: ItemId) -> Look {
        w.track_theme();
        let t = w.theme_of(item);
        Look {
            face: t.colour(FACE),
            track: t.colour(look::token(Token::ClockTrack)),
            events: t.colour(EVENTS),
            present: t.colour(PRESENT),
            secondary: t.colour(SECONDARY),
            band: t.numbers[Token::ClockRangeWidth as usize].clamp(1.0, 12.0),
        }
    }
}

pub const TICKS: u32 = 60;
pub const LABELLED_RADIUS: f32 = 128.0;

pub fn ring(g: &Geometry, offset_ms: i64) -> f32 {
    let w = |s: &str| s.chars().count() as f32 * 6.0;
    let label = if g.aperture_ms == civil::HOUR || g.aperture_ms <= 60 * SECOND {
        w(if g.aperture_ms < 12 * SECOND {
            "00.000"
        } else {
            "00"
        })
    } else {
        w(&tick_text(g.now_ms, offset_ms, g.aperture_ms)).max(w(&tick_text(
            g.now_ms + g.aperture_ms,
            offset_ms,
            g.aperture_ms,
        )))
    };
    (label + 16.0).min(g.radius() * 0.45)
}

pub fn tick_text(at: i64, offset_ms: i64, aperture_ms: i64) -> String {
    let (h, m, s) = civil::hms(at, offset_ms);
    if aperture_ms == civil::HOUR {
        format!("{m:02}")
    } else if aperture_ms < 12 * SECOND {
        format!("{s:02}.{:03}", (at + offset_ms).rem_euclid(SECOND))
    } else if aperture_ms <= 60 * SECOND {
        format!("{s:02}")
    } else if aperture_ms < 12 * MINUTE {
        format!("{h:02}:{m:02}:{s:02}")
    } else if aperture_ms >= DAY {
        let (_, mo, d) = civil::civil_from_days((at + offset_ms).div_euclid(DAY));
        format!("{mo:02}-{d:02} {h:02}:{m:02}")
    } else {
        format!("{h:02}:{m:02}")
    }
}

fn tick(g: &Geometry, cursor: Cursor, offset_ms: i64, i: u32) -> (f64, i64) {
    let local = TAU * f64::from(i) / f64::from(TICKS);
    let now_local = local_phase(g.now_ms, offset_ms, g.aperture_ms);
    let ahead = (local - now_local).rem_euclid(TAU);
    let at = g.now_ms + (ahead / TAU * g.aperture_ms as f64).round() as i64;
    let angle = match cursor {
        Cursor::Moving => local,
        Cursor::Fixed => ahead,
    };
    (angle, at)
}

pub fn circles(g: &Geometry, look: &Look, out: &mut Vec<Stroke>) {
    let r = g.radius();
    let inner = r - ring(g, 0);
    let n = ((TAU / f64::from(crate::draw::MAX_TURN)).ceil() as usize).max(8);
    for radius in [r, inner] {
        let pts: Vec<[f32; 2]> = (0..=n)
            .map(|k| {
                let a = TAU * k as f64 / n as f64;
                [r + radius * a.sin() as f32, r - radius * a.cos() as f32]
            })
            .collect();
        polyline(&pts, 1.0, look.track, out);
    }
}

pub fn dial(g: &Geometry, cursor: Cursor, offset_ms: i64, look: &Look, out: &mut Vec<Stroke>) {
    match g.mode {
        Mode::Coiled => {
            let r = g.radius();
            let short = r < LABELLED_RADIUS;
            for i in 0..TICKS {
                let (a, _) = tick(g, cursor, offset_ms, i);
                let major = i % 5 == 0;
                let len = match (major, short) {
                    (true, false) => 11.0,
                    (false, false) => 5.0,
                    (true, true) => 7.0,
                    (false, true) => 3.0,
                };
                out.push(Stroke {
                    a: g.polar(a, r),
                    b: g.polar(a, r - len),
                    width: if major { 1.4 } else { 1.0 },
                    colour: look.track,
                });
            }
        }
        Mode::Straight => {
            let (a, b) = g.track();
            out.push(Stroke {
                a,
                b,
                width: 1.2,
                colour: look.track,
            });
            let (step, _) = straight_step(g);
            let first = (g.now_ms + offset_ms).div_euclid(step) * step - offset_ms + step;
            let mut t = first;
            while t <= g.now_ms + g.aperture_ms {
                let p = g.point(t, 0.0);
                out.push(Stroke {
                    a: [p[0], p[1] - 6.0],
                    b: p,
                    width: 1.0,
                    colour: look.track,
                });
                t += step;
            }
        }
    }
}

pub fn straight_step(g: &Geometry) -> (i64, i64) {
    const STEPS: [i64; 16] = [
        SECOND,
        2 * SECOND,
        5 * SECOND,
        10 * SECOND,
        30 * SECOND,
        MINUTE,
        2 * MINUTE,
        5 * MINUTE,
        10 * MINUTE,
        30 * MINUTE,
        civil::HOUR,
        3 * civil::HOUR,
        6 * civil::HOUR,
        12 * civil::HOUR,
        DAY,
        30 * DAY,
    ];
    let (a, b) = g.track();
    let px_per_ms = f64::from(b[0] - a[0]) / g.aperture_ms.max(1) as f64;
    let fits = |s: i64, min: f64| s as f64 * px_per_ms >= min && g.aperture_ms / s <= 128;
    let step = STEPS
        .iter()
        .copied()
        .find(|&s| fits(s, 12.0))
        .unwrap_or(30 * DAY);
    let label = STEPS
        .iter()
        .copied()
        .filter(|&s| s % step == 0)
        .find(|&s| fits(s, 85.0))
        .unwrap_or(30 * DAY);
    (step, label)
}

pub fn tick_labels(g: &Geometry, cursor: Cursor, offset_ms: i64) -> Vec<([f32; 2], String)> {
    match g.mode {
        Mode::Coiled => {
            let r = g.radius();
            if r < LABELLED_RADIUS {
                return Vec::new();
            }
            let mid = r - ring(g, offset_ms) * 0.5;
            (0..TICKS)
                .step_by(5)
                .map(|i| {
                    let (a, at) = tick(g, cursor, offset_ms, i);
                    (g.polar(a, mid), tick_text(at, offset_ms, g.aperture_ms))
                })
                .collect()
        }
        Mode::Straight => {
            let (step, label) = straight_step(g);
            let first = (g.now_ms + offset_ms).div_euclid(label) * label - offset_ms + label;
            let mut out = Vec::new();
            let mut t = first;
            while t <= g.now_ms + g.aperture_ms {
                let p = g.point(t, 0.0);
                let text = if step < MINUTE {
                    civil::hh_mm_ss(t, offset_ms)
                } else if g.aperture_ms >= DAY {
                    let (_, mo, d) = civil::civil_from_days((t + offset_ms).div_euclid(DAY));
                    format!("{mo:02}-{d:02} {}", civil::hh_mm(t, offset_ms))
                } else {
                    civil::hh_mm(t, offset_ms)
                };
                out.push(([p[0], p[1] - 23.0], text));
                t += label;
            }
            out
        }
    }
}

pub fn band_colour(look: &Look, order: u32, selected: bool, past: bool) -> u32 {
    let c = if selected {
        look.present
    } else if order == 0 {
        look.events
    } else {
        let (h, s, l) = hsl(look.events);
        let h = (h + 137.5 * order as f32).rem_euclid(360.0);
        from_hsl(h, s.max(0.55), l.clamp(0.40, 0.70))
    };
    if past { fade(c, 0.7) } else { c }
}

fn unpremul(c: u32) -> (f32, f32, f32, f32) {
    let a = (c >> 24) as f32 / 255.0;
    let ch = |s: u32| {
        if a > 0.0 {
            ((c >> s) & 255) as f32 / 255.0 / a
        } else {
            0.0
        }
    };
    (ch(0), ch(8), ch(16), a)
}

fn hsl(c: u32) -> (f32, f32, f32) {
    let (r, g, b, _) = unpremul(c);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> u32 {
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let f = |t: f32| {
        let t = t.rem_euclid(1.0);
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0).round().clamp(0.0, 255.0) as u8
    };
    let h = h / 360.0;
    rgba(f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0), 255)
}

pub(crate) fn fade(c: u32, alpha: f32) -> u32 {
    let m = |s: u32| ((((c >> s) & 255) as f32 * alpha).round() as u32) << s;
    m(0) | m(8) | m(16) | m(24)
}

pub fn lane_offset(look: &Look, lane: u16) -> f32 {
    4.0 + look.band * 0.5 + f32::from(lane) * (look.band + 3.0)
}

pub fn band(
    g: &Geometry,
    look: &Look,
    b: &Band,
    colour: u32,
    out: &mut Vec<Stroke>,
    hit: &mut Vec<[f32; 2]>,
) {
    let off = lane_offset(look, b.lane);
    match b.until_ms {
        Some(until) => {
            let at = hit.len();
            g.samples(b.from_ms, until, off, hit);
            polyline(&hit[at..], look.band, colour, out);
        }
        None => {
            let (p0, p1, dot) = match g.mode {
                Mode::Coiled => {
                    let a = g.angle(b.from_ms);
                    let r = g.radius();
                    (
                        g.polar(a, r - 3.0),
                        g.polar(a, r + 3.0),
                        g.polar(a, r + off),
                    )
                }
                Mode::Straight => {
                    let p = g.point(b.from_ms, 0.0);
                    (
                        [p[0], p[1] - 3.0],
                        [p[0], p[1] + 3.0],
                        g.point(b.from_ms, off),
                    )
                }
            };
            out.push(Stroke {
                a: p0,
                b: p1,
                width: 1.2,
                colour,
            });
            out.push(Stroke {
                a: [dot[0] - 1.2, dot[1]],
                b: [dot[0] + 1.2, dot[1]],
                width: 2.4,
                colour,
            });
            hit.push(dot);
        }
    }
}

pub fn rests(e: &Entry, at: i64, aperture_ms: i64) -> bool {
    e.queue.is_none() && e.from_ms > at && e.until_ms.is_none_or(|u| u < at + aperture_ms)
}

pub fn hand(g: &Geometry, offset_ms: i64, look: &Look) -> Stroke {
    let a = g.angle(g.now_ms);
    let r = g.radius();
    Stroke {
        a: g.polar(a, r - ring(g, offset_ms)),
        b: g.polar(a, r),
        width: 1.2,
        colour: look.present,
    }
}

pub fn nearest<K: Copy>(hits: &[(K, Vec<[f32; 2]>)], p: [f32; 2]) -> Option<(K, f32)> {
    let mut best: Option<(K, f32)> = None;
    for (entry, pts) in hits {
        for w in pts
            .windows(2)
            .map(|w| (w[0], w[1]))
            .chain(pts.first().filter(|_| pts.len() == 1).map(|&q| (q, q)))
        {
            let d = segment_distance(p, w.0, w.1);
            if d <= 12.0 && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((*entry, d));
            }
        }
    }
    best
}

fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (x, y) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
    (x * x + y * y).sqrt()
}

pub fn describe(
    entries: &[Entry],
    bands: &[Band],
    now: i64,
    offset_ms: i64,
    aperture_ms: i64,
) -> String {
    let mut s = match bands.len() {
        0 => "Nothing scheduled in this window".to_string(),
        1 => "1 scheduled".to_string(),
        n => format!("{n} scheduled"),
    };
    for b in bands.iter().take(20) {
        let e = &entries[b.entry];
        s.push_str(&format!(
            "; {} {}",
            e.title,
            super::entries::time_label(e, now, offset_ms, aperture_ms)
        ));
        if b.past {
            s.push_str(" · past");
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::castle::geometry::phase;
    use crate::civil::HOUR;

    const T0: i64 = 1_795_773_600_000;

    fn geo(mode: Mode, now: i64, aperture: i64) -> Geometry {
        Geometry {
            mode,
            size: [420.0, 420.0],
            now_ms: now,
            aperture_ms: aperture,
            phase: phase(Cursor::Moving, now, 0, aperture),
        }
    }

    #[test]
    fn tick_labels_say_the_time_each_position_next_reaches() {
        assert_eq!(tick_text(T0 + 5 * MINUTE, 0, HOUR), "05");
        assert_eq!(tick_text(T0 + 5 * MINUTE, 0, 2 * HOUR), "10:05");
        assert_eq!(tick_text(T0 + 5 * SECOND, 0, 30 * SECOND), "05");
        assert_eq!(tick_text(T0 + 5_250, 0, 10 * SECOND), "05.250");
        assert_eq!(tick_text(T0, 0, 5 * MINUTE), "10:00:00");
        assert_eq!(tick_text(T0, 0, DAY), "11-27 10:00");
        let g = geo(Mode::Coiled, T0 + 15 * MINUTE, HOUR);
        let labels = tick_labels(&g, Cursor::Moving, 0);
        assert_eq!(labels.len(), 12);
        assert_eq!(labels[0].1, "00");
        assert_eq!(labels[3].1, "15");
        assert!(
            labels[0].0[1] < 210.0 && (labels[0].0[0] - 210.0).abs() < 0.01,
            "00 at the top: {:?}",
            labels[0].0
        );
        let small = Geometry {
            size: [300.0, 300.0],
            ..g
        };
        assert!(tick_labels(&small, Cursor::Moving, 0).is_empty());
    }

    #[test]
    fn the_dial_is_two_circles_and_sixty_ticks() {
        let g = geo(Mode::Coiled, T0, HOUR);
        let mut out = Vec::new();
        circles(&g, &Look::default(), &mut out);
        let circle = (TAU / f64::from(crate::draw::MAX_TURN)).ceil() as usize;
        assert_eq!(out.len(), 2 * circle);
        out.clear();
        dial(&g, Cursor::Moving, 0, &Look::default(), &mut out);
        assert_eq!(out.len(), 60);
        let ring = ring(&g, 0);
        assert!((ring - 28.0).abs() < 0.01, "\"00\" plus 16 px: {ring}");
    }

    #[test]
    fn the_timeline_ticks_stay_twelve_pixels_apart() {
        let g = geo(Mode::Straight, T0, HOUR);
        let (step, label) = straight_step(&g);
        assert_eq!(step, 2 * MINUTE);
        assert_eq!(label, 30 * MINUTE, "labels at least 85 px apart");
        let labels = tick_labels(&g, Cursor::Moving, 0);
        assert_eq!(
            labels.iter().map(|l| l.1.as_str()).collect::<Vec<_>>(),
            ["10:30", "11:00"]
        );
    }

    #[test]
    fn colours_turn_by_the_golden_angle_and_the_selection_is_marked() {
        let look = Look::default();
        assert_eq!(band_colour(&look, 0, false, false), look.events);
        assert_ne!(
            band_colour(&look, 1, false, false),
            band_colour(&look, 2, false, false)
        );
        assert_eq!(band_colour(&look, 3, true, false), look.present);
        assert_eq!(
            band_colour(&look, 0, false, true) >> 24,
            (255.0f32 * 0.7).round() as u32
        );
    }

    #[test]
    fn a_press_finds_the_nearest_band_within_twelve_pixels() {
        let hits = vec![(0, vec![[0.0, 0.0], [100.0, 0.0]]), (1, vec![[50.0, 20.0]])];
        assert_eq!(nearest(&hits, [50.0, 5.0]), Some((0, 5.0)));
        assert_eq!(nearest(&hits, [50.0, 16.0]).map(|h| h.0), Some(1));
        assert_eq!(nearest(&hits, [50.0, 40.0]), None);
    }

    #[test]
    fn a_band_rests_on_the_dial_only_when_nothing_of_it_is_clipped() {
        let e = |from: i64, until: Option<i64>| Entry {
            key: 1,
            record: 1,
            title: "a".into(),
            category: crate::castle::entries::Category::Timed,
            origin: crate::castle::entries::Origin::Manual,
            preview: false,
            from_ms: from,
            until_ms: until,
            queue: None,
            quantity: "".into(),
            estimate_min: None,
            dates: (None, None),
            intended_ms: None,
            rule: None,
            order: 0,
        };
        assert!(
            rests(&e(T0 + 20 * MINUTE, Some(T0 + 30 * MINUTE)), T0, HOUR),
            "ahead and within the aperture"
        );
        assert!(rests(&e(T0 + 20 * MINUTE, None), T0, HOUR), "a point ahead");
        assert!(
            !rests(&e(T0 - 10 * MINUTE, Some(T0 + 5 * MINUTE)), T0, HOUR),
            "running: clipped at the hand"
        );
        assert!(
            !rests(&e(T0 + 50 * MINUTE, Some(T0 + 2 * HOUR)), T0, HOUR),
            "reaching past the aperture"
        );
        assert!(
            !rests(&e(T0 - 30 * MINUTE, Some(T0 - 5 * MINUTE)), T0, HOUR),
            "past: a point at the hand"
        );
        let queued = Entry {
            queue: Some((5 * MINUTE, 20 * MINUTE)),
            ..e(0, None)
        };
        assert!(
            !rests(&queued, T0, HOUR),
            "queued work goes with the cursor"
        );
    }
}
