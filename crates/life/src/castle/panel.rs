//! The Time Castle's controls (TC66–TC92): a panel over the whole clock with the tabs "Clock",
//! "Agenda", "Stopwatch" and "Sound". Built while open, released when closed; every field's text,
//! draft and the stopwatch are kept with the clock (TC66).

use super::entries::{self, Category, Entry};
use super::geometry::{Cursor, Mode};
use super::{Cards, Ctx, MAX_APERTURE_MS, SoundMode, Tab};
use crate::civil::{self, DAY, MINUTE, SECOND};
use lince_content::reactive::RtExt;
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, INK};
use lince_controls::theme::Token;
use std::rc::Rc;
use std::sync::Arc;

/// The panel, over the whole clock (10 px inset, 18 px padding, 12 between its parts, 20 px
/// corners, "Panel background", no edge: the old panel).
pub(crate) fn panel(w: &mut World, host: NodeIdx, cx: &Rc<Ctx>) {
    let card = w.node(
        host,
        NodeKind::Box,
        LayoutStyle {
            free_pos: [10.0, 10.0],
            ..LayoutStyle::column()
        }
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0))
        .pad(18.0)
        .gap(12.0)
        .clip(),
        Visual {
            fill: look::PANEL,
            radius: 20.0,
            ..Visual::NONE
        },
    );
    look::block_input(w, card);
    w.semantics(
        card,
        Semantics {
            role: Role::Group,
            name: Some("Time Castle".into()),
            ..Default::default()
        },
    );
    let head = look::row(w, card, 8.0);
    let title = w.label(
        head,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(look::SECTION, INK),
        "Time Castle",
    );
    w.semantics(
        title,
        Semantics {
            role: Role::Label,
            name: Some("Time Castle".into()),
            ..Default::default()
        },
    );
    let k = cx.k.clone();
    let close = w.node(
        head,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(CLOSE, CLOSE)
            .align(Align::Centre, Align::Centre),
        Visual {
            fill: look::PANEL,
            border: 1.0,
            border_colour: TRACK,
            radius: CLOSE * 0.5,
            shadow: None,
        },
    );
    lince_controls::icon::glyph(w, close, lince_controls::icon::Icon::Close, 16.0, INK);
    look::make_button(w, close, Some("Hide clock controls".into()), move |w| {
        w.set(k.controls, false)
    });
    look::tip(w, close, "Hide clock controls", false);
    let tabs = look::row(w, card, 8.0);
    w.semantics(
        tabs,
        Semantics {
            role: Role::TabList,
            name: Some("Clock controls".into()),
            ..Default::default()
        },
    );
    for (name, tab) in [
        ("Clock", Tab::Clock),
        ("Agenda", Tab::Agenda),
        ("Stopwatch", Tab::Stopwatch),
        ("Sound", Tab::Sound),
    ] {
        let k = cx.k.clone();
        let b = button(w, tabs, name, move |w| w.set(k.tab, tab));
        let k2 = cx.k.clone();
        w.effect(move |w| {
            let on = w.get(k2.tab) == tab;
            w.set_visual(b, chip(if on { TAB_ON } else { TAB_OFF }));
            w.semantics(
                b,
                Semantics {
                    role: Role::Tab,
                    name: Some(name.into()),
                    selected: Some(on),
                    ..Default::default()
                },
            );
        });
    }
    let body = w.node(
        card,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(10.0),
        Visual::NONE,
    );
    let c = cx.clone();
    w.effect(move |w| {
        let tab = w.get(c.k.tab);
        let c = c.clone();
        w.untrack(|w| match tab {
            Tab::Clock => clock_tab(w, body, &c),
            Tab::Agenda => agenda_tab(w, body, &c),
            Tab::Stopwatch => super::timer::tab(w, body, &c),
            Tab::Sound => sound_tab(w, body, &c),
        });
    });
}

/// The close button's side.
const CLOSE: f32 = 28.0;
/// "Clock track", and the tints of the tabs and the cursor's choices (the old panel's: the open
/// tab "Clock events" at 20 %, the others "Clock track" at 25 %; the chosen cursor 25 % and 15 %).
const TRACK: u32 = look::token(Token::ClockTrack);
const TAB_ON: u32 = look::faded(look::token(Token::ClockEvent), 51);
const TAB_OFF: u32 = look::faded(TRACK, 64);
const CHOICE_ON: u32 = look::faded(look::token(Token::ClockEvent), 64);
const CHOICE_OFF: u32 = look::faded(TRACK, 38);

/// The look of the panel's buttons: no edge, 8 px corners, `fill` behind (the old panel's).
fn chip(fill: u32) -> Visual {
    Visual {
        fill,
        radius: 8.0,
        ..Visual::NONE
    }
}

/// A button of the panel (the old panel's: "Panel background", no edge, 8 px corners, padding 8 ×
/// 5, at least 30 high, a 14 px label); its accessible name and tooltip are its label.
fn button(w: &mut World, parent: NodeIdx, s: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle {
            padding: [8.0, 5.0, 8.0, 5.0],
            min: [0.0, 30.0],
            ..LayoutStyle::default()
        },
        look::text(look::BODY, INK),
        s,
    );
    w.set_visual(n, chip(look::PANEL));
    look::make_button(w, n, Some(s.into()), f);
    look::tip(w, n, s, false);
    n
}

/// A panel button whose label a computation keeps current (its name is its label).
fn toggle(
    w: &mut World,
    parent: NodeIdx,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = w.bound_label(
        parent,
        LayoutStyle {
            padding: [8.0, 5.0, 8.0, 5.0],
            min: [0.0, 30.0],
            ..LayoutStyle::default()
        },
        look::text(look::BODY, INK),
        label,
    );
    w.set_visual(n, chip(look::PANEL));
    look::make_button(w, n, None, f);
    n
}

/// A captioned field of the panel: a 13 px caption, then the editor the width of the panel.
fn field(w: &mut World, parent: NodeIdx, caption: &str, value: &str, max_chars: usize) -> NodeIdx {
    look::field(w, parent, caption, value, max_chars)
}

/// "Now {MM-DD HH:MM:SS ±HH:MM}" (TC73), and the same form for agenda times (TC62, TC64).
pub fn stamp(ms: i64, offset_ms: i64) -> String {
    let (_, mo, d) = civil::civil_from_days((ms + offset_ms).div_euclid(DAY));
    let o = offset_ms / MINUTE;
    format!(
        "{mo:02}-{d:02} {} {}{:02}:{:02}",
        civil::hh_mm_ss(ms, offset_ms),
        if o < 0 { '-' } else { '+' },
        o.abs() / 60,
        o.abs() % 60
    )
}

/// What "Apply settings" accepts (TC71): minutes from one second to 366 days less 10 minutes, and an
/// exact IANA zone the Program's database knows.
pub fn parse_aperture(text: &str) -> Option<i64> {
    let m: f64 = text.trim().parse().ok()?;
    let ms = (m * MINUTE as f64).round();
    (m.is_finite() && ms >= SECOND as f64 && ms <= MAX_APERTURE_MS as f64).then_some(ms as i64)
}

fn clock_tab(w: &mut World, body: NodeIdx, cx: &Rc<Ctx>) {
    let body = w.node(
        body,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(10.0)
            .scroll_y(),
        Visual::NONE,
    );
    let k = cx.k.clone();
    let r1 = look::row(w, body, 8.0);
    let k1 = k.clone();
    button(w, r1, "Untwist / Coil", move |w| {
        let m = w.peek(k1.mode).unwrap_or_default();
        w.set(
            k1.mode,
            if m == Mode::Coiled {
                Mode::Straight
            } else {
                Mode::Coiled
            },
        );
    });
    let c = cx.clone();
    button(w, r1, "Schedule source", move |w| {
        w.set(c.k.controls, false);
        w.emit(c.scope, c.edit_source, Rc::new(c.item));
    });
    let c = cx.clone();
    button(w, r1, "Theme and tokens", move |w| {
        w.emit(c.scope, c.customise, Rc::new(c.item))
    });
    let r2 = look::row(w, body, 8.0);
    for (name, cursor) in [
        ("Cursor moves", Cursor::Moving),
        ("Cursor stays at top", Cursor::Fixed),
    ] {
        let k2 = k.clone();
        let b = button(w, r2, name, move |w| w.set(k2.cursor, cursor));
        let k3 = k.clone();
        w.effect(move |w| {
            let on = w.get(k3.cursor) == cursor;
            w.set_visual(b, chip(if on { CHOICE_ON } else { CHOICE_OFF }));
        });
    }
    let ap_text = k.aperture_text.borrow().clone();
    let ap = field(w, body, "Aperture (minutes)", &ap_text, 32);
    let r4 = body;
    let k4 = k.clone();
    toggle(
        w,
        r4,
        move |w| {
            if w.get(k4.cards) == Cards::Floating {
                "Cards: floating".into()
            } else {
                "Cards: on hover".into()
            }
        },
        {
            let k = k.clone();
            move |w| {
                let floating = w.peek(k.cards) == Some(Cards::Floating);
                w.set(
                    k.cards,
                    if floating {
                        Cards::Hover
                    } else {
                        Cards::Floating
                    },
                );
                w.set(
                    k.status,
                    Arc::from(if floating {
                        "Cards appear when hovering a point or range"
                    } else {
                        "Floating cards enabled"
                    }),
                );
            }
        },
    );
    let k5 = k.clone();
    toggle(
        w,
        r4,
        move |w| {
            if w.get(k5.physics) {
                "Card physics: on".into()
            } else {
                "Card physics: off".into()
            }
        },
        {
            let k = k.clone();
            move |w| {
                let on = !w.peek(k.physics).unwrap_or(true);
                w.set(k.physics, on);
                w.set(
                    k.status,
                    Arc::from(if on {
                        "Card physics enabled"
                    } else {
                        "Card physics disabled"
                    }),
                );
            }
        },
    );
    let k6 = k.clone();
    toggle(
        w,
        r4,
        move |w| {
            if w.get(k6.past) {
                "Past tasks: on".into()
            } else {
                "Past tasks: off".into()
            }
        },
        {
            let k = k.clone();
            move |w| {
                let on = !w.peek(k.past).unwrap_or(true);
                w.set(k.past, on);
            }
        },
    );
    let z_text = k.zone_text.borrow().clone();
    let zone = field(w, body, "Timezone", &z_text, 64);
    let c = cx.clone();
    button(w, body, "Apply settings", move |w| {
        let (a, z) = (look::field_text(w, ap), look::field_text(w, zone));
        let Some(ms) = parse_aperture(&a) else {
            return w.set(
                c.k.status,
                Arc::from("Enter positive minutes within 366 days"),
            );
        };
        if !c.zones.known(&z) {
            return w.set(
                c.k.status,
                Arc::from("Enter a valid IANA timezone, such as America/Sao_Paulo"),
            );
        }
        w.set(c.k.aperture, ms);
        w.set(c.k.zone, Arc::from(z.as_str()));
        w.set_field_text(ap, &super::minutes_text(ms));
        w.set(c.k.status, Arc::from("Clock settings saved"));
    });
    let k7 = k.clone();
    w.on_cleanup(move |w| {
        *k7.aperture_text.borrow_mut() = w.field_text(ap).map(Arc::from).unwrap_or_default();
        *k7.zone_text.borrow_mut() = w.field_text(zone).map(Arc::from).unwrap_or_default();
    });
    let c = cx.clone();
    w.bound_label(
        body,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(11.0, INK),
        move |w| {
            let now = c.clock.second(w) * SECOND;
            let zone = w.get(c.k.zone);
            let name = w.get(c.k.source_name);
            let source = if !name.is_empty() {
                name.lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(56)
                    .collect::<String>()
            } else if w.get(c.k.source).is_empty() {
                "Local schedule".into()
            } else {
                "Custom schedule".into()
            };
            match w.read(c.offset) {
                Some(o) => format!("Now {} · {zone} · {source}", stamp(now, o)).into(),
                None => format!("Now {} · {zone} · {source}", stamp(now, 0)).into(),
            }
        },
    );
    let c = cx.clone();
    let st = w.bound_label(
        body,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(11.0, INK),
        move |w| super::status_text(w, &c),
    );
    w.semantics(
        st,
        Semantics {
            role: Role::Label,
            name: Some("clock status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let c = cx.clone();
    button(w, body, "Refresh schedule", move |w| {
        let sub = c.k.sub;
        if let Some((q, d)) = w
            .store
            .subs
            .get(&sub)
            .map(|s| (s.query.clone(), s.demand.clone()))
        {
            w.subscribe(sub, q, d);
        }
        w.set(c.k.status, Arc::from("Refreshing schedule source"));
    });
}

/// An agenda row (TC76): a heading, or an entry.
#[derive(Clone, Debug, PartialEq)]
enum Line {
    Heading(&'static str),
    Entry(Entry),
}

/// The agenda's lines (TC76, TC79): without a selection, the overdue and all-day entries of the
/// window and the timed entries overlapping the next aperture, under their headings; with one, only
/// the selected entry.
fn agenda(
    es: &[Entry],
    now: i64,
    aperture: i64,
    selected: Option<lince_content::bus::RowKey>,
) -> Vec<Line> {
    if let Some(key) = selected {
        return es
            .iter()
            .filter(|e| e.key == key)
            .cloned()
            .map(Line::Entry)
            .collect();
    }
    let mut groups: [Vec<&Entry>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for e in es {
        let (from, until) = e.time_at(now);
        match e.category {
            Category::Overdue => groups[0].push(e),
            Category::AllDay => groups[1].push(e),
            Category::Timed if from < now + aperture && until.unwrap_or(from) >= now => {
                groups[2].push(e)
            }
            Category::Timed => {}
        }
    }
    let mut out = Vec::new();
    for (g, heading) in groups
        .iter_mut()
        .zip(["Overdue work", "All-day work", "Future schedule"])
    {
        if g.is_empty() {
            continue;
        }
        g.sort_by(|a, b| {
            a.time_at(now)
                .0
                .cmp(&b.time_at(now).0)
                .then(a.key.cmp(&b.key))
        });
        out.push(Line::Heading(heading));
        out.extend(g.iter().map(|e| Line::Entry((*e).clone())));
    }
    out
}

/// An entry's agenda text (TC77): its category, its headline (56 characters, then "…") and its
/// time label; a projection preview says so.
fn agenda_text(e: &Entry, now: i64, offset: i64, aperture: i64) -> String {
    let cat = match e.category {
        Category::Timed => "Scheduled · ",
        Category::AllDay => "All day · ",
        Category::Overdue => "Overdue · ",
    };
    let head = super::headline(&e.title);
    let preview = if e.preview {
        " · projection preview (read only)"
    } else {
        ""
    };
    format!(
        "{cat}{head}\n{}{preview}",
        entries::time_label(e, now, offset, aperture)
    )
}

/// The agenda's page size (the old agenda's).
const AGENDA_PAGE: usize = 20;

/// The agenda (TC75–TC79), as the old one: "All scheduled work" with "Previous" and "Next" when
/// there are several pages, "{n} occurrence(s) · page {p} / {P}", then twenty entries a page, each
/// run of one category under its heading, each entry a full-width button with "Try another date"
/// under it, or its origin when it is the selection.
fn agenda_tab(w: &mut World, body: NodeIdx, cx: &Rc<Ctx>) {
    let page = w.signal(0usize);
    let c = cx.clone();
    let lines = w.memo(move |w| {
        let now = c.clock.second(w) * SECOND;
        let now = now - now.rem_euclid(MINUTE);
        let es = w.read(c.entries);
        let a = w.get(c.k.aperture);
        let sel = w.get(c.k.selected).map(|s| s.0);
        Rc::new(agenda(&es, now, a, sel))
    });
    let paged = w.memo(move |w| {
        let mut heading = None;
        let mut all: Vec<(Option<&'static str>, Entry)> = Vec::new();
        for l in w.read(lines).iter() {
            match l {
                Line::Heading(h) => heading = Some(*h),
                Line::Entry(e) => all.push((heading, e.clone())),
            }
        }
        let pages = all.len().div_ceil(AGENDA_PAGE).max(1);
        let at = w.get(page).min(pages - 1);
        let count = all.len();
        let shown: Vec<(Option<&'static str>, Entry)> = all
            .into_iter()
            .skip(at * AGENDA_PAGE)
            .take(AGENDA_PAGE)
            .collect();
        Rc::new((at, pages, count, shown))
    });
    let pane = w.node(
        body,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(10.0)
            .scroll_y(),
        Visual::NONE,
    );
    w.semantics(
        pane,
        Semantics {
            role: Role::List,
            name: Some("agenda".into()),
            ..Default::default()
        },
    );
    let c = cx.clone();
    w.effect(move |w| {
        let p = w.read(paged);
        let c = c.clone();
        w.untrack(|w| {
            let (at, pages, count, shown) = &*p;
            let top = look::row(w, pane, 8.0);
            let k = c.k.clone();
            button(w, top, "All scheduled work", move |w| {
                w.set(k.selected, None)
            });
            if *pages > 1 {
                let (at, pages) = (*at, *pages);
                button(w, top, "Previous", move |w| {
                    w.set(page, at.saturating_sub(1))
                });
                button(w, top, "Next", move |w| {
                    w.set(page, (at + 1).min(pages - 1))
                });
            }
            look::label(
                w,
                pane,
                look::STATUS,
                INK,
                &format!("{count} occurrence(s) · page {} / {pages}", at + 1),
            );
            let now = c.clock.now_ms();
            let offset = w.read(c.offset).unwrap_or(0);
            let a = w.peek(c.k.aperture).unwrap_or(civil::HOUR);
            let selected = w.peek(c.k.selected).flatten().is_some();
            let mut last = None;
            for (heading, e) in shown {
                if *heading != last {
                    if let Some(h) = heading {
                        look::label(w, pane, look::SUBTITLE, INK, h);
                    }
                    last = *heading;
                }
                let text = agenda_text(e, now, offset, a);
                let (c2, e2) = (c.clone(), e.clone());
                let b = button(w, pane, &text, move |w| c2.select(w, &e2));
                w.set_layout(
                    b,
                    LayoutStyle {
                        padding: [8.0, 5.0, 8.0, 5.0],
                        min: [0.0, 30.0],
                        ..LayoutStyle::default().w(Sizing::Fill(1.0))
                    },
                );
                w.semantics(
                    b,
                    Semantics {
                        role: Role::Button,
                        name: Some(text.replace('\n', " ").into()),
                        ..Default::default()
                    },
                );
                if selected {
                    look::paragraph(w, pane, 11.0, INK, &entries::origin_text(e, offset));
                } else if !e.preview {
                    let (c3, r) = (c.clone(), e.record);
                    button(w, pane, "Try another date", move |w| {
                        w.emit(c3.scope, c3.what_if, Rc::new(r))
                    });
                }
            }
            if *count == 0 {
                look::label(
                    w,
                    pane,
                    look::STATUS,
                    INK,
                    "No scheduled work in this window",
                );
            }
        });
    });
}

/// The sound's line (TC81): "{mode · }volume {N}% · {voice}", the voice by its id.
pub fn sound_line(s: &super::SoundDef) -> String {
    let voice = if s.voice.is_empty() {
        "system voice"
    } else {
        &s.voice
    };
    sound_line_named(s, voice)
}

/// The sound's line with the voice's name.
fn sound_line_named(s: &super::SoundDef, voice: &str) -> String {
    let mode = match s.mode {
        SoundMode::Off => "Sound off · ",
        SoundMode::Blip => "Blip · ",
        SoundMode::Speak => "Spoken titles · ",
    };
    format!("{mode}volume {}% · {voice}", s.volume)
}

fn sound_tab(w: &mut World, body: NodeIdx, cx: &Rc<Ctx>) {
    let body = w.node(
        body,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(10.0)
            .scroll_y(),
        Visual::NONE,
    );
    let k = cx.k.clone();
    let r1 = look::row(w, body, 8.0);
    for (name, mode) in [
        ("Sound off", SoundMode::Off),
        ("Blip", SoundMode::Blip),
        ("Speak title", SoundMode::Speak),
    ] {
        let k1 = k.clone();
        button(w, r1, name, move |w| {
            let mut s = w.peek(k1.sound).unwrap_or_default();
            s.mode = mode;
            w.set(k1.sound, s);
        });
    }
    let (k3, cues) = (k.clone(), cx.cues.clone());
    w.bound_label(
        body,
        LayoutStyle::default(),
        look::text(look::STATUS, INK),
        move |w| {
            let s = w.get(k3.sound);
            match &cues {
                Some(cues) => {
                    let voice = cues.voice_name(w, &s.voice);
                    sound_line_named(&s, &voice).into()
                }
                None => sound_line(&s).into(),
            }
        },
    );
    let err = w.signal(Arc::<str>::from(""));
    let cues = cx.cues.clone();
    look::status(w, body, "sound status", move |w| match &cues {
        Some(cues) => cues.error(w),
        None => w.get(err),
    });
    let r2 = look::row(w, body, 8.0);
    for (name, step) in [("Volume −", -10i32), ("Volume +", 10)] {
        let k4 = k.clone();
        button(w, r2, name, move |w| {
            let mut s = w.peek(k4.sound).unwrap_or_default();
            s.volume = (i32::from(s.volume) + step).clamp(0, 100) as u8;
            w.set(k4.sound, s);
        });
    }
    let (k5, cues) = (k.clone(), cx.cues.clone());
    button(w, r2, "Next voice", move |w| {
        let Some(cues) = &cues else {
            return w.set(
                err,
                Arc::from("Title speech is unavailable: no speech output is installed"),
            );
        };
        let mut s = w.peek(k5.sound).unwrap_or_default();
        let next = cues.next_voice(w, &s.voice);
        if next != s.voice {
            s.voice = next;
            w.set(k5.sound, s);
        }
    });
    let (k6, cues) = (k.clone(), cx.cues.clone());
    button(w, r2, "Test sound", move |w| {
        let Some(cues) = &cues else {
            return w.set(
                err,
                Arc::from("Interface sound is unavailable: no sound output is installed"),
            );
        };
        let s = w.peek(k6.sound).unwrap_or_default();
        cues.test(w, &s);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::castle::entries::Origin;

    fn e(key: u64, cat: Category, from: i64) -> Entry {
        Entry {
            key,
            record: key,
            title: format!("E{key}").into(),
            category: cat,
            origin: Origin::Manual,
            preview: false,
            from_ms: from,
            until_ms: None,
            queue: None,
            quantity: "".into(),
            estimate_min: None,
            dates: (None, None),
            intended_ms: None,
            rule: None,
            order: key as u32,
        }
    }

    #[test]
    fn the_aperture_is_minutes_within_366_days() {
        assert_eq!(parse_aperture("60"), Some(civil::HOUR));
        assert_eq!(parse_aperture(" 0.5 "), Some(30 * SECOND));
        assert_eq!(parse_aperture("0"), None);
        assert_eq!(
            parse_aperture("527041"),
            None,
            "more than 366 days less 10 minutes"
        );
        assert_eq!(parse_aperture("hour"), None);
    }

    #[test]
    fn the_agenda_groups_overdue_all_day_and_the_future() {
        let t0 = 1_795_773_600_000;
        let es = vec![
            e(1, Category::Timed, t0 + 10 * MINUTE),
            e(2, Category::AllDay, 0),
            e(3, Category::Overdue, t0 - civil::HOUR),
            e(4, Category::Timed, t0 + 3 * civil::HOUR),
        ];
        let lines = agenda(&es, t0, civil::HOUR, None);
        let names: Vec<String> = lines
            .iter()
            .map(|l| match l {
                Line::Heading(h) => h.to_string(),
                Line::Entry(e) => e.title.to_string(),
            })
            .collect();
        assert_eq!(
            names,
            [
                "Overdue work",
                "E3",
                "All-day work",
                "E2",
                "Future schedule",
                "E1"
            ]
        );
        assert_eq!(
            agenda(&es, t0, civil::HOUR, Some(4)).len(),
            1,
            "a selection lists only itself"
        );
        assert_eq!(stamp(t0, -3 * civil::HOUR), "11-27 07:00:00 -03:00");
        assert_eq!(
            sound_line(&crate::castle::SoundDef::default()),
            "Sound off · volume 60% · system voice"
        );
    }
}
