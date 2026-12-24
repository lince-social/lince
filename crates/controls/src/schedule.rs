//! The schedule editor (parity SE): a "Date / time" button beside a date field opens a popup to
//! set the field to a calendar date (all day) or to a precise instant entered as a local date,
//! time and IANA time zone, choosing between the two instants of a time that occurs twice when
//! clocks go back.
//!
//! Content has no time-zone database (`05x`), so what needs one comes from the Program through a
//! [`Zones`] it installs ([`set_zones`]); without one, only UTC is known.

use crate::look::{self, INK};
use crate::popup::{self, PopupDef};
use lince_content::bus::{FieldId, RecordId, Value};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, PopupSide, layer};
use lince_content::world::{Builder, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The longest date or instant, in bytes (the backend's `MAX_TIME_BYTES`).
pub const MAX_TIME_BYTES: usize = 64;
/// The editor's width, or the output's less 16 px where that is narrower.
pub const WIDTH: f32 = 340.0;
const HEIGHT: f32 = 430.0;

/// Civil time with a time-zone database, from the Program (the backend's `nucleus::schedule`).
pub trait Zones {
    /// The device's IANA time zone, if it has a valid one.
    fn local_zone(&self) -> Option<String>;
    /// Today's date in `zone`, as YYYY-MM-DD.
    fn today(&self, zone: &str) -> String;
    /// The instants (RFC 3339) of a local date and time in `zone`: one, or two when the time occurs
    /// twice; an error message for an unknown zone, a malformed time or a time that does not exist.
    fn civil_instants(&self, date: &str, time: &str, zone: &str) -> Result<Vec<String>, String>;
    /// The local date (YYYY-MM-DD) and time (HH:MM:SS, with fractions when there are any) of an
    /// instant in `zone`; `None` for an unknown zone.
    fn in_zone(&self, instant: &str, zone: &str) -> Option<(String, String)>;
    /// Whether `zone` is a known IANA time zone.
    fn known(&self, zone: &str) -> bool;
}

/// UTC only: what the editor knows without the Program's database.
#[derive(Clone, Copy, Debug, Default)]
pub struct UtcOnly;

impl Zones for UtcOnly {
    fn local_zone(&self) -> Option<String> {
        None
    }

    fn today(&self, _zone: &str) -> String {
        let days = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| (d.as_secs() / 86_400) as i64);
        let (y, m, d) = civil_from_days(days);
        format!("{y:04}-{m:02}-{d:02}")
    }

    fn civil_instants(&self, date: &str, time: &str, zone: &str) -> Result<Vec<String>, String> {
        if !self.known(zone) {
            return Err("Unknown IANA timezone".into());
        }
        parse_date(date).ok_or("Enter a valid date and HH:MM or HH:MM:SS time")?;
        let t = parse_time(time).ok_or("Enter a valid date and HH:MM or HH:MM:SS time")?;
        Ok(vec![format!("{date}T{t}+00:00")])
    }

    fn in_zone(&self, instant: &str, zone: &str) -> Option<(String, String)> {
        if !self.known(zone) {
            return None;
        }
        let (ms, _) = parse_instant(instant)?;
        let days = ms.div_euclid(86_400_000);
        let rest = ms.rem_euclid(86_400_000);
        let (y, m, d) = civil_from_days(days);
        let (h, mi, s, frac) = (
            rest / 3_600_000,
            rest / 60_000 % 60,
            rest / 1000 % 60,
            rest % 1000,
        );
        let time = if frac == 0 {
            format!("{h:02}:{mi:02}:{s:02}")
        } else {
            format!("{h:02}:{mi:02}:{s:02}.{frac:03}")
        };
        Some((format!("{y:04}-{m:02}-{d:02}"), time))
    }

    fn known(&self, zone: &str) -> bool {
        matches!(zone, "UTC" | "Etc/UTC")
    }
}

thread_local! {
    static ZONES: RefCell<Rc<dyn Zones>> = RefCell::new(Rc::new(UtcOnly));
}

/// Installs the Program's time-zone database for every schedule editor on this thread.
pub fn set_zones(z: Rc<dyn Zones>) {
    ZONES.with(|c| *c.borrow_mut() = z);
}

fn zones() -> Rc<dyn Zones> {
    ZONES.with(|c| c.borrow().clone())
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day count.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// An exact YYYY-MM-DD date with a year from 1 to 9999.
pub fn parse_date(s: &str) -> Option<(i64, u32, u32)> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| {
        s.get(r)
            .filter(|t| t.bytes().all(|c| c.is_ascii_digit()))
            .and_then(|t| t.parse::<u32>().ok())
    };
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || d == 0 {
        return None;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let max = match m {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (d <= max).then_some((i64::from(y), m, d))
}

/// HH:MM or HH:MM:SS with optional fractions, as HH:MM:SS[.fff…].
pub fn parse_time(s: &str) -> Option<String> {
    let parts: Vec<&str> = s.split(':').collect();
    let two = |t: &str, max: u32| {
        (t.len() == 2 && t.bytes().all(|c| c.is_ascii_digit()))
            .then(|| t.parse::<u32>().ok())
            .flatten()
            .filter(|v| *v <= max)
    };
    match parts.as_slice() {
        [h, m] => Some(format!("{:02}:{:02}:00", two(h, 23)?, two(m, 59)?)),
        [h, m, sec] => {
            let (whole, frac) = sec
                .split_once('.')
                .map_or((*sec, None), |(a, b)| (a, Some(b)));
            let s2 = two(whole, 59)?;
            match frac {
                Some(f)
                    if !f.is_empty() && f.len() <= 9 && f.bytes().all(|c| c.is_ascii_digit()) =>
                {
                    Some(format!("{:02}:{:02}:{s2:02}.{f}", two(h, 23)?, two(m, 59)?))
                }
                Some(_) => None,
                None => Some(format!("{:02}:{:02}:{s2:02}", two(h, 23)?, two(m, 59)?)),
            }
        }
        _ => None,
    }
}

/// An RFC 3339 instant: its Unix milliseconds and its offset in minutes.
pub fn parse_instant(s: &str) -> Option<(i64, i32)> {
    if s.len() > MAX_TIME_BYTES || s.len() < 20 {
        return None;
    }
    let (y, m, d) = parse_date(s.get(0..10)?)?;
    if !matches!(s.as_bytes()[10], b'T' | b't' | b' ') {
        return None;
    }
    let rest = &s[11..];
    let (time, off) = if let Some(t) = rest.strip_suffix(['Z', 'z']) {
        (t, 0)
    } else {
        let i = rest.rfind(['+', '-'])?;
        let (t, o) = rest.split_at(i);
        let sign = if o.starts_with('-') { -1 } else { 1 };
        let (oh, om) = o[1..].split_once(':')?;
        let (oh, om) = (oh.parse::<i32>().ok()?, om.parse::<i32>().ok()?);
        if o.len() != 6 || oh > 23 || om > 59 {
            return None;
        }
        (t, sign * (oh * 60 + om))
    };
    let t = parse_time(time)?;
    if time.len() < 8 {
        return None;
    }
    let (hms, frac) = t.split_once('.').map_or((t.as_str(), ""), |(a, b)| (a, b));
    let v: Vec<i64> = hms.split(':').filter_map(|x| x.parse().ok()).collect();
    let ms_frac: i64 = format!("{frac:0<3}")[..3].parse().unwrap_or(0);
    let local = days_from_civil(y, m, d) * 86_400_000
        + v[0] * 3_600_000
        + v[1] * 60_000
        + v[2] * 1000
        + ms_frac;
    let ms = local - i64::from(off) * 60_000;
    (ms >= 0).then_some((ms, off))
}

/// A schedule value: a calendar date or an instant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimeValue {
    Date(String),
    Instant(String),
}

/// Reads a schedule value as the backend does (`TimeValue::parse`).
pub fn parse_value(s: &str) -> Result<TimeValue, String> {
    if s.len() > MAX_TIME_BYTES {
        return Err("Scheduling time exceeds 64 bytes".into());
    }
    if s.len() == 10 {
        return parse_date(s)
            .map(|_| TimeValue::Date(s.to_string()))
            .ok_or_else(|| "Use an exact YYYY-MM-DD date".into());
    }
    parse_instant(s)
        .map(|_| TimeValue::Instant(s.to_string()))
        .ok_or_else(|| "Use YYYY-MM-DD or an RFC3339 timestamp with a timezone".into())
}

/// What the editor sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// A Record's field: an edit shown at once, confirmed or refused by the backend.
    Cell { record: RecordId, field: FieldId },
    /// A text field's own text.
    Field(NodeIdx),
}

struct State {
    target: Target,
    button: Cell<NodeIdx>,
    open: Cell<Option<ItemId>>,
    /// The three fields while the editor is open, and what they started with.
    fields: Cell<Option<[NodeIdx; 3]>>,
    initial: RefCell<[String; 3]>,
    status: Signal<Arc<str>>,
    saving: Signal<bool>,
    /// The instants of a time that occurs twice, offered as choices.
    folds: Signal<Vec<Arc<str>>>,
}

fn current(w: &World, t: Target) -> String {
    match t {
        Target::Cell { record, field } => match w.store.peek(record, field) {
            Value::None => String::new(),
            v => v.display().to_string(),
        },
        Target::Field(n) => w.field_text(n).unwrap_or("").trim().to_string(),
    }
}

/// A "Date / time" button under `parent` that opens the schedule editor for `target`. Returns the
/// button.
pub fn schedule_button(w: &mut World, parent: NodeIdx, target: Target) -> NodeIdx {
    let st = Rc::new(State {
        target,
        button: Cell::new(lince_content::rows::NIL),
        open: Cell::new(None),
        fields: Cell::new(None),
        initial: RefCell::new(Default::default()),
        status: w.signal(Arc::from("")),
        saving: w.signal(false),
        folds: w.signal(Vec::new()),
    });
    let s = st.clone();
    let b = look::button(w, parent, "Date / time", move |w| open(w, &s));
    st.button.set(b);
    popup::picker_trigger(w, b);
    b
}

fn open(w: &mut World, st: &Rc<State>) {
    if st.open.get().is_some() {
        close(w, st);
        return;
    }
    let z = zones();
    let local = z.local_zone();
    let zone = local.clone().unwrap_or_else(|| "UTC".into());
    let value = current(w, st.target);
    let (date, time) = match parse_value(&value) {
        Ok(TimeValue::Date(d)) => (d, String::new()),
        Ok(TimeValue::Instant(i)) => z
            .in_zone(&i, &zone)
            .unwrap_or_else(|| (z.today(&zone), String::new())),
        Err(_) => (z.today(&zone), String::new()),
    };
    *st.initial.borrow_mut() = [date, time, zone];
    w.set(
        st.status,
        Arc::from(if w.peek(st.saving) == Some(true) {
            look::tr(look::Tr::Saving)
        } else if local.is_some() {
            ""
        } else {
            "Device timezone unavailable; using UTC."
        }),
    );
    w.set(st.folds, Vec::new());
    let s = st.clone();
    let build: Builder = Rc::new(move |w: &mut World, _item, root| editor(w, root, &s));
    let s = st.clone();
    let on_close: popup::OnClose = Rc::new(move |_w: &mut World| {
        s.open.set(None);
        s.fields.set(None);
    });
    let p = popup::picker(
        w,
        st.button.get(),
        PopupDef {
            title: "Scheduled time".into(),
            size: [WIDTH, HEIGHT],
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        Some(on_close),
    );
    st.open.set(p);
}

fn close(w: &mut World, st: &State) {
    if let Some(p) = st.open.get() {
        popup::close(w, p);
    }
}

fn say(w: &mut World, st: &State, msg: &str) {
    w.set(st.status, Arc::from(msg));
}

/// Writes the value and closes the editor; a Record's refusal reopens the reason in the editor.
fn save(w: &mut World, st: &Rc<State>, v: String) {
    match st.target {
        Target::Cell { record, field } => {
            if w.peek(st.saving) != Some(false) {
                return;
            }
            let draft = fields(w, st);
            let editor = st
                .fields
                .get()
                .map(|nodes| (nodes[0], w.rows.ver[nodes[0] as usize]));
            w.set(st.saving, true);
            let id = w.mutate(
                record,
                field,
                if v.is_empty() {
                    Value::None
                } else {
                    Value::Text(v.into())
                },
            );
            say(w, st, look::tr(look::Tr::Saving));
            let s = st.clone();
            w.on_receipt(id, move |w, result| {
                if w.peek(s.saving).is_none() {
                    return;
                }
                w.set(s.saving, false);
                if s.open.get().is_none() {
                    return;
                }
                let unchanged = editor.is_some_and(|(node, binding)| {
                    w.rows.is_live(node) && w.rows.ver[node as usize] == binding
                }) && fields(w, &s) == draft;
                match result {
                    Ok(()) if unchanged => close(w, &s),
                    Ok(()) => say(
                        w,
                        &s,
                        "Previous time saved. Review the current fields before applying.",
                    ),
                    Err(reason) => w.set(s.status, format!("Time was not saved. {reason}").into()),
                }
            });
        }
        Target::Field(n) => {
            if !w.rows.is_live(n) {
                return say(w, st, "Scheduling field is closed");
            }
            w.set_field_text(n, &v);
            close(w, st);
        }
    }
}

fn fields(w: &World, st: &State) -> Option<[String; 3]> {
    st.fields.get().map(|f| f.map(|n| look::field_text(w, n)))
}

fn apply(w: &mut World, st: &Rc<State>) {
    let Some([date, time, zone]) = fields(w, st) else {
        return;
    };
    w.set(st.folds, Vec::new());
    if time.is_empty() {
        return match parse_value(&date) {
            Ok(TimeValue::Date(_)) => save(w, st, date),
            _ => say(w, st, "Enter an exact YYYY-MM-DD date"),
        };
    }
    match zones().civil_instants(&date, &time, &zone) {
        Ok(v) if v.len() == 1 => save(w, st, v[0].clone()),
        Ok(v) => {
            say(w, st, "This time occurs twice. Choose its timezone offset:");
            w.set(st.folds, v.into_iter().map(Arc::from).collect());
        }
        Err(e) => say(w, st, &e),
    }
}

fn show_zone(w: &mut World, st: &Rc<State>) {
    let Some([_, _, zone]) = fields(w, st) else {
        return;
    };
    let z = zones();
    if !z.known(&zone) {
        return say(w, st, "Enter a valid IANA timezone");
    }
    let saved = current(w, st.target);
    let Ok(TimeValue::Instant(at)) = parse_value(&saved) else {
        return say(w, st, "The saved endpoint has no precise time");
    };
    let Some((d, t)) = z.in_zone(&at, &zone) else {
        return say(w, st, "Enter a valid IANA timezone");
    };
    if let Some([fd, ft, _]) = st.fields.get() {
        w.set_field_text(fd, &d);
        w.set_field_text(ft, &t);
    }
    say(w, st, "Showing the saved instant in the selected zone");
}

/// The editor's rows, built in the popup's item.
fn editor(w: &mut World, root: NodeIdx, st: &Rc<State>) {
    let frame = w.node(
        root,
        lince_content::rows::NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(look::PANEL_PAD)
            .gap(look::CASTLE_GAP)
            .scroll_y(),
        look::floating_visual(),
    );
    look::block_input(w, frame);
    look::label(w, frame, look::INPUT, INK, "Scheduled time");
    let init = st.initial.borrow().clone();
    let mut nodes = [lince_content::rows::NIL; 3];
    for (k, name) in [
        "Date (YYYY-MM-DD)",
        "Time (HH:MM, optional seconds; blank for all day)",
        "IANA timezone",
    ]
    .iter()
    .enumerate()
    {
        nodes[k] = look::field(w, frame, name, &init[k], MAX_TIME_BYTES);
    }
    st.fields.set(Some(nodes));
    let s = st.clone();
    look::button(w, frame, "Show saved time in this zone", move |w| {
        show_zone(w, &s)
    });
    let status = st.status;
    look::report(w, frame, "Scheduled time status", move |w| w.get(status));
    let folds = look::column(w, frame, 4.0);
    let s = st.clone();
    w.effect(move |w| {
        let v = w.get(s.folds);
        for inst in v {
            let s2 = s.clone();
            let t = inst.to_string();
            look::guarded_button(w, folds, &inst, s.saving, move |w| save(w, &s2, t.clone()));
        }
    });
    let row = look::wrap_row(w, frame);
    let s = st.clone();
    look::guarded_button(w, row, look::tr(look::Tr::Apply), st.saving, move |w| {
        apply(w, &s)
    });
    let s = st.clone();
    look::guarded_button(w, row, "All day", st.saving, move |w| {
        if let Some([_, ft, _]) = s.fields.get() {
            w.set_field_text(ft, "");
        }
        apply(w, &s);
    });
    let s = st.clone();
    look::guarded_button(w, row, look::tr(look::Tr::Clear), st.saving, move |w| {
        save(w, &s, String::new())
    });
    let s = st.clone();
    look::button(w, row, look::tr(look::Tr::Close), move |w| close(w, &s));
    let s = st.clone();
    popup::escape_closes(w, frame, Rc::new(move |w| close(w, &s)));
    w.focus_field(nodes[0]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_times_and_instants_read_as_the_backend_reads_them() {
        assert_eq!(parse_date("2026-02-29"), None);
        assert_eq!(parse_date("2028-02-29"), Some((2028, 2, 29)));
        assert_eq!(parse_date("2026-1-08"), None);
        assert_eq!(parse_time("9:30"), None);
        assert_eq!(parse_time("09:30"), Some("09:30:00".into()));
        assert_eq!(parse_time("23:59:59.5"), Some("23:59:59.5".into()));
        assert_eq!(parse_time("24:00"), None);
        assert_eq!(
            parse_value("2026-10-08"),
            Ok(TimeValue::Date("2026-10-08".into()))
        );
        assert_eq!(
            parse_value("2026-13-08").unwrap_err(),
            "Use an exact YYYY-MM-DD date"
        );
        assert!(matches!(
            parse_value("2026-10-08T12:30:00+02:00"),
            Ok(TimeValue::Instant(_))
        ));
        assert_eq!(parse_instant("1970-01-01T00:00:01Z"), Some((1000, 0)));
        assert_eq!(parse_instant("1970-01-01T02:00:00+02:00"), Some((0, 120)));
        for d in [0i64, 1, -1, 19_000, 2_932_896] {
            let (y, m, dd) = civil_from_days(d);
            assert_eq!(days_from_civil(y, m, dd), d);
        }
        let z = UtcOnly;
        assert_eq!(
            z.civil_instants("2026-10-08", "12:30", "UTC"),
            Ok(vec!["2026-10-08T12:30:00+00:00".into()])
        );
        assert_eq!(
            z.civil_instants("2026-10-08", "12:30", "Mars/Olympus")
                .unwrap_err(),
            "Unknown IANA timezone"
        );
        assert_eq!(
            z.in_zone("2026-10-08T14:30:00+02:00", "UTC"),
            Some(("2026-10-08".into(), "12:30:00".into()))
        );
    }
}
