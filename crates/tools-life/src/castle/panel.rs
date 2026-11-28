//! The Time Castle's controls (TC66–TC92): a panel over the whole clock with the tabs "Clock",
//! "Agenda", "Stopwatch" and "Sound". Built while open, released when closed; every field's text,
//! draft and the stopwatch are kept with the clock (TC66).

use super::entries::{self, Category, Entry};
use super::geometry::{Cursor, Mode};
use super::{Cards, Ctx, SoundMode, Tab, MAX_APERTURE_MS};
use crate::civil::{self, DAY, MINUTE, SECOND};
use lince_content::reactive::RtExt;
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, ACCENT, INK, MUTED};
use std::rc::Rc;
use std::sync::Arc;

/// The panel, over the whole clock (10 px inset, 18 px padding, 20 px corners).
pub(crate) fn panel(w: &mut World, host: NodeIdx, cx: &Rc<Ctx>) {
    let card = w.node(host, NodeKind::Box, LayoutStyle { free_pos: [10.0, 10.0], ..LayoutStyle::column() }.w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(18.0).gap(10.0), Visual { fill: look::SURFACE, border: 1.0, border_colour: look::BORDER, radius: 20.0, shadow: None });
    look::block_input(w, card);
    w.semantics(card, Semantics { role: Role::Group, name: Some("Time Castle".into()), ..Default::default() });
    let head = look::row(w, card, 8.0);
    let title = w.label(head, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(16.0, INK), "Time Castle");
    w.semantics(title, Semantics { role: Role::Label, name: Some("Time Castle".into()), ..Default::default() });
    let k = cx.k.clone();
    let close = look::button(w, head, "×", move |w| w.set(k.controls, false));
    w.semantics(close, Semantics { role: Role::Button, name: Some("Hide clock controls".into()), ..Default::default() });
    look::tip(w, close, "Hide clock controls", false);
    // The tabs, the open one highlighted.
    let tabs = look::row(w, card, 6.0);
    w.semantics(tabs, Semantics { role: Role::TabList, name: Some("Clock controls".into()), ..Default::default() });
    for (name, tab) in [("Clock", Tab::Clock), ("Agenda", Tab::Agenda), ("Stopwatch", Tab::Stopwatch), ("Sound", Tab::Sound)] {
        let k = cx.k.clone();
        let b = w.label(tabs, LayoutStyle::default().pad(4.0), look::text(look::BODY, ACCENT), name);
        look::make_button(w, b, Some(name.into()), move |w| w.set(k.tab, tab));
        let k2 = cx.k.clone();
        w.effect(move |w| {
            let on = w.get(k2.tab) == tab;
            w.set_visual(b, if on { Visual { fill: look::SELECTED, radius: 4.0, ..Visual::NONE } } else { Visual::NONE });
            w.semantics(b, Semantics { role: Role::Tab, name: Some(name.into()), selected: Some(on), ..Default::default() });
        });
    }
    let body = w.node(card, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).gap(8.0), Visual::NONE);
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

/// "Now {MM-DD HH:MM:SS ±HH:MM}" (TC73), and the same form for agenda times (TC62, TC64).
pub fn stamp(ms: i64, offset_ms: i64) -> String {
    let (_, mo, d) = civil::civil_from_days((ms + offset_ms).div_euclid(DAY));
    let o = offset_ms / MINUTE;
    format!("{mo:02}-{d:02} {} {}{:02}:{:02}", civil::hh_mm_ss(ms, offset_ms), if o < 0 { '-' } else { '+' }, o.abs() / 60, o.abs() % 60)
}

/// What "Apply settings" accepts (TC71): minutes from one second to 366 days less 10 minutes, and an
/// exact IANA zone the Program's database knows.
pub fn parse_aperture(text: &str) -> Option<i64> {
    let m: f64 = text.trim().parse().ok()?;
    let ms = (m * MINUTE as f64).round();
    (m.is_finite() && ms >= SECOND as f64 && ms <= MAX_APERTURE_MS as f64).then_some(ms as i64)
}

fn clock_tab(w: &mut World, body: NodeIdx, cx: &Rc<Ctx>) {
    let k = cx.k.clone();
    // Mode, source, theme (TC68).
    let r1 = look::row(w, body, 8.0);
    let k1 = k.clone();
    look::toggle(w, r1, move |w| if w.get(k1.mode) == Mode::Coiled { "Untwist".into() } else { "Coil".into() }, {
        let k = k.clone();
        move |w| {
            let m = w.peek(k.mode).unwrap_or_default();
            w.set(k.mode, if m == Mode::Coiled { Mode::Straight } else { Mode::Coiled });
        }
    });
    let c = cx.clone();
    look::button(w, r1, "Schedule source", move |w| {
        w.set(c.k.controls, false);
        w.emit(c.scope, c.edit_source, Rc::new(c.item));
    });
    let c = cx.clone();
    look::button(w, r1, "Theme and tokens", move |w| w.emit(c.scope, c.customise, Rc::new(c.item)));
    // The cursor (TC69), the current one highlighted.
    let r2 = look::row(w, body, 8.0);
    for (name, cursor) in [("Cursor moves", Cursor::Moving), ("Cursor stays at top", Cursor::Fixed)] {
        let k2 = k.clone();
        let b = look::button(w, r2, name, move |w| w.set(k2.cursor, cursor));
        let k3 = k.clone();
        w.effect(move |w| {
            let on = w.get(k3.cursor) == cursor;
            w.set_visual(b, if on { Visual { fill: look::SELECTED, radius: 4.0, ..Visual::NONE } } else { Visual::NONE });
        });
    }
    // Aperture, cards, physics, past tasks, zone, "Apply settings" (TC70–TC72).
    let r3 = look::row(w, body, 8.0);
    look::label(w, r3, look::SMALL, MUTED, "Aperture (minutes)");
    let ap_text = k.aperture_text.borrow().clone();
    let ap = look::input(w, r3, LayoutStyle::default().w(Sizing::Fixed(90.0)).pad(4.0), "Aperture (minutes)", &ap_text, 32);
    let r4 = look::row(w, body, 8.0);
    let k4 = k.clone();
    look::toggle(w, r4, move |w| if w.get(k4.cards) == Cards::Floating { "Cards: floating".into() } else { "Cards: on hover".into() }, {
        let k = k.clone();
        move |w| {
            let floating = w.peek(k.cards) == Some(Cards::Floating);
            w.set(k.cards, if floating { Cards::Hover } else { Cards::Floating });
            w.set(k.status, Arc::from(if floating { "Cards appear when hovering a point or range" } else { "Floating cards enabled" }));
        }
    });
    let k5 = k.clone();
    look::toggle(w, r4, move |w| if w.get(k5.physics) { "Card physics: on".into() } else { "Card physics: off".into() }, {
        let k = k.clone();
        move |w| {
            let on = !w.peek(k.physics).unwrap_or(true);
            w.set(k.physics, on);
            w.set(k.status, Arc::from(if on { "Card physics enabled" } else { "Card physics disabled" }));
        }
    });
    let k6 = k.clone();
    look::toggle(w, r4, move |w| if w.get(k6.past) { "Past tasks: on".into() } else { "Past tasks: off".into() }, {
        let k = k.clone();
        move |w| {
            let on = !w.peek(k.past).unwrap_or(true);
            w.set(k.past, on);
        }
    });
    let r5 = look::row(w, body, 8.0);
    look::label(w, r5, look::SMALL, MUTED, "Timezone");
    let z_text = k.zone_text.borrow().clone();
    let zone = look::input(w, r5, LayoutStyle::default().w(Sizing::Fixed(200.0)).pad(4.0), "Timezone", &z_text, 64);
    let c = cx.clone();
    look::button(w, r5, "Apply settings", move |w| {
        let (a, z) = (look::field_text(w, ap), look::field_text(w, zone));
        let Some(ms) = parse_aperture(&a) else {
            return w.set(c.k.status, Arc::from("Enter positive minutes within 366 days"));
        };
        if !c.zones.known(&z) {
            return w.set(c.k.status, Arc::from("Enter a valid IANA timezone, such as America/Sao_Paulo"));
        }
        w.set(c.k.aperture, ms);
        w.set(c.k.zone, Arc::from(z.as_str()));
        w.set_field_text(ap, &super::minutes_text(ms));
        w.set(c.k.status, Arc::from("Clock settings saved"));
    });
    // The fields' text is kept while the controls are closed (TC66).
    let k7 = k.clone();
    w.on_cleanup(move |w| {
        *k7.aperture_text.borrow_mut() = w.field_text(ap).map(Arc::from).unwrap_or_default();
        *k7.zone_text.borrow_mut() = w.field_text(zone).map(Arc::from).unwrap_or_default();
    });
    // "Now …" (TC73), the status (TC74) and "Refresh schedule".
    let c = cx.clone();
    w.bound_label(body, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(look::SMALL, MUTED), move |w| {
        let now = c.clock.second(w) * SECOND;
        let zone = w.get(c.k.zone);
        let name = w.get(c.k.source_name);
        let source = if !name.is_empty() {
            name.lines().next().unwrap_or("").chars().take(56).collect::<String>()
        } else if w.get(c.k.source).is_empty() {
            "Local schedule".into()
        } else {
            "Custom schedule".into()
        };
        match w.read(c.offset) {
            Some(o) => format!("Now {} · {zone} · {source}", stamp(now, o)).into(),
            None => format!("Now {} · {zone} · {source}", stamp(now, 0)).into(),
        }
    });
    let c = cx.clone();
    let st = w.bound_label(body, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(look::SMALL, INK), move |w| super::status_text(w, &c));
    w.semantics(st, Semantics { role: Role::Label, name: Some("clock status".into()), live: Some(Live::Polite), ..Default::default() });
    let c = cx.clone();
    look::button(w, body, "Refresh schedule", move |w| {
        let sub = c.k.sub;
        if let Some((q, d)) = w.store.subs.get(&sub).map(|s| (s.query.clone(), s.demand.clone())) {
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
fn agenda(es: &[Entry], now: i64, aperture: i64, selected: Option<lince_content::bus::RowKey>) -> Vec<Line> {
    if let Some(key) = selected {
        return es.iter().filter(|e| e.key == key).cloned().map(Line::Entry).collect();
    }
    let mut groups: [Vec<&Entry>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for e in es {
        let (from, until) = e.time_at(now);
        match e.category {
            Category::Overdue => groups[0].push(e),
            Category::AllDay => groups[1].push(e),
            Category::Timed if from < now + aperture && until.unwrap_or(from) >= now => groups[2].push(e),
            Category::Timed => {}
        }
    }
    let mut out = Vec::new();
    for (g, heading) in groups.iter_mut().zip(["Overdue work", "All-day work", "Future schedule"]) {
        if g.is_empty() {
            continue;
        }
        g.sort_by(|a, b| a.time_at(now).0.cmp(&b.time_at(now).0).then(a.key.cmp(&b.key)));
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
    let preview = if e.preview { " · projection preview (read only)" } else { "" };
    format!("{cat}{head}\n{}{preview}", entries::time_label(e, now, offset, aperture))
}

fn agenda_tab(w: &mut World, body: NodeIdx, cx: &Rc<Ctx>) {
    let c = cx.clone();
    let lines = w.memo(move |w| {
        let now = c.clock.second(w) * SECOND;
        let now = now - now.rem_euclid(MINUTE);
        let es = w.read(c.entries);
        let a = w.get(c.k.aperture);
        let sel = w.get(c.k.selected).map(|s| s.0);
        Rc::new(agenda(&es, now, a, sel))
    });
    let top = look::row(w, body, 8.0);
    let k = cx.k.clone();
    look::button(w, top, "All scheduled work", move |w| w.set(k.selected, None));
    w.bound_label(top, LayoutStyle::default(), look::text(look::SMALL, MUTED), move |w| {
        let n = w.read(lines).iter().filter(|l| matches!(l, Line::Entry(_))).count();
        if n == 1 { "1 occurrence".into() } else { format!("{n} occurrences").into() }
    });
    let holder = look::column(w, body, 0.0);
    w.effect(move |w| {
        if w.read(lines).is_empty() {
            w.untrack(|w| look::label(w, holder, look::BODY, MUTED, "No scheduled work in this window"));
        }
    });
    // One continuous list (TC75, TC76 changed).
    let c = cx.clone();
    let build: lince_content::list::RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
        let row = w.owner_node(list, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0).pad(2.0), Visual::NONE);
        let line = w.memo(move |w| {
            let i = w.get(index) as usize;
            w.read(lines).get(i).cloned()
        });
        let c = c.clone();
        w.effect(move |w| {
            let Some(l) = w.read(line) else { return };
            let c = c.clone();
            w.untrack(|w| match l {
                Line::Heading(h) => {
                    let n = w.label(row, LayoutStyle::default().pad(4.0), look::text(look::BODY, INK), h);
                    w.semantics(n, Semantics { role: Role::Label, name: Some(h.into()), ..Default::default() });
                }
                Line::Entry(e) => {
                    let now = c.clock.now_ms();
                    let offset = w.untrack(|w| w.read(c.offset)).unwrap_or(0);
                    let a = w.peek(c.k.aperture).unwrap_or(civil::HOUR);
                    let text = agenda_text(&e, now, offset, a);
                    let b = w.node(row, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).pad(6.0), look::control_visual());
                    w.label(b, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(look::SMALL, INK), &text);
                    let (c2, e2) = (c.clone(), e.clone());
                    look::make_button(w, b, Some(text.replace('\n', " ").into()), move |w| c2.select(w, &e2));
                    if w.peek(c.k.selected).flatten().is_some() {
                        look::paragraph(w, row, look::SMALL, MUTED, &entries::origin_text(&e, offset));
                    } else if !e.preview {
                        let (c3, r) = (c.clone(), e.record);
                        look::button(w, row, "Try another date", move |w| w.emit(c3.scope, c3.what_if, Rc::new(r)));
                    }
                }
            });
        });
        w.semantics(row, Semantics { role: Role::ListItem, ..Default::default() });
        row
    });
    let est = |_: u32| 56.0;
    let list = w.list(body, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual::NONE, lince_content::list::ListDef { count: 0, row_h: 56.0, estimate: Some(&est) }, build);
    w.semantics(list, Semantics { role: Role::List, name: Some("agenda".into()), ..Default::default() });
    w.effect(move |w| {
        let n = w.read(lines).len() as u32;
        w.set_list_count(list, n);
    });
}

/// The sound's line (TC81): "{mode · }volume {N}% · {voice}", the voice by its id.
pub fn sound_line(s: &super::SoundDef) -> String {
    let voice = if s.voice.is_empty() { "system voice" } else { &s.voice };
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
    let k = cx.k.clone();
    let r1 = look::row(w, body, 8.0);
    for (name, mode) in [("Sound off", SoundMode::Off), ("Blip", SoundMode::Blip), ("Speak title", SoundMode::Speak)] {
        let k1 = k.clone();
        let b = look::button(w, r1, name, move |w| {
            let mut s = w.peek(k1.sound).unwrap_or_default();
            s.mode = mode;
            w.set(k1.sound, s);
        });
        let k2 = k.clone();
        w.effect(move |w| {
            let on = w.get(k2.sound).mode == mode;
            w.set_visual(b, if on { Visual { fill: look::SELECTED, radius: 4.0, ..Visual::NONE } } else { Visual::NONE });
        });
    }
    let (k3, cues) = (k.clone(), cx.cues.clone());
    w.bound_label(body, LayoutStyle::default(), look::text(look::SMALL, INK), move |w| {
        let s = w.get(k3.sound);
        match &cues {
            Some(cues) => {
                let voice = cues.voice_name(w, &s.voice);
                sound_line_named(&s, &voice).into()
            }
            None => sound_line(&s).into(),
        }
    });
    // The last sound error (TC87): the cue service's, or this panel's when there is no service.
    let err = w.signal(Arc::<str>::from(""));
    let cues = cx.cues.clone();
    look::status(w, body, "sound status", move |w| match &cues {
        Some(cues) => cues.error(w),
        None => w.get(err),
    });
    let r2 = look::row(w, body, 8.0);
    for (name, step) in [("Volume −", -10i32), ("Volume +", 10)] {
        let k4 = k.clone();
        look::button(w, r2, name, move |w| {
            let mut s = w.peek(k4.sound).unwrap_or_default();
            s.volume = (i32::from(s.volume) + step).clamp(0, 100) as u8;
            w.set(k4.sound, s);
        });
    }
    // "Next voice" (TC86): the first press loads the voices, then each in turn.
    let (k5, cues) = (k.clone(), cx.cues.clone());
    look::button(w, r2, "Next voice", move |w| {
        let Some(cues) = &cues else { return w.set(err, Arc::from("Title speech is unavailable: no speech output is installed")) };
        let mut s = w.peek(k5.sound).unwrap_or_default();
        let next = cues.next_voice(w, &s.voice);
        if next != s.voice {
            s.voice = next;
            w.set(k5.sound, s);
        }
    });
    // "Test sound" (TC86): the current mode once, a blip when the sound is off.
    let (k6, cues) = (k.clone(), cx.cues.clone());
    look::button(w, r2, "Test sound", move |w| {
        let Some(cues) = &cues else { return w.set(err, Arc::from("Interface sound is unavailable: no sound output is installed")) };
        let s = w.peek(k6.sound).unwrap_or_default();
        cues.test(w, &s);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::castle::entries::Origin;

    fn e(key: u64, cat: Category, from: i64) -> Entry {
        Entry { key, record: key, title: format!("E{key}").into(), category: cat, origin: Origin::Manual, preview: false, from_ms: from, until_ms: None, queue: None, quantity: "".into(), estimate_min: None, dates: (None, None), intended_ms: None, rule: None, order: key as u32 }
    }

    #[test]
    fn the_aperture_is_minutes_within_366_days() {
        assert_eq!(parse_aperture("60"), Some(civil::HOUR));
        assert_eq!(parse_aperture(" 0.5 "), Some(30 * SECOND));
        assert_eq!(parse_aperture("0"), None);
        assert_eq!(parse_aperture("527041"), None, "more than 366 days less 10 minutes");
        assert_eq!(parse_aperture("hour"), None);
    }

    #[test]
    fn the_agenda_groups_overdue_all_day_and_the_future() {
        let t0 = 1_795_773_600_000;
        let es = vec![e(1, Category::Timed, t0 + 10 * MINUTE), e(2, Category::AllDay, 0), e(3, Category::Overdue, t0 - civil::HOUR), e(4, Category::Timed, t0 + 3 * civil::HOUR)];
        let lines = agenda(&es, t0, civil::HOUR, None);
        let names: Vec<String> = lines.iter().map(|l| match l {
            Line::Heading(h) => h.to_string(),
            Line::Entry(e) => e.title.to_string(),
        }).collect();
        assert_eq!(names, ["Overdue work", "E3", "All-day work", "E2", "Future schedule", "E1"]);
        assert_eq!(agenda(&es, t0, civil::HOUR, Some(4)).len(), 1, "a selection lists only itself");
        assert_eq!(stamp(t0, -3 * civil::HOUR), "11-27 07:00:00 -03:00");
        assert_eq!(sound_line(&crate::castle::SoundDef::default()), "Sound off · volume 60% · system voice");
    }
}
