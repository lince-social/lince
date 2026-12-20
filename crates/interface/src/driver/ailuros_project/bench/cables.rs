//! The **Cables** group (10, "Author a cable"): `Author cable` writes one cable of
//! `bench/cables.json` from its id, mating face, the placements its two ends plug into, its
//! length, its shield and its cavities (`1:J5.1>P5.1; 2:J5.2>P5.2 return 1; 3:J5.3>P5.3 via S1`);
//! `Record cable reading` keeps one leg's resistance (or `open`) under the physical cable's serial.
//! `Continuity checklist` lists every leg of every cable with what each physical cable read, and
//! `Harnesses` what 05 routes. Both writes are guarded Source edits, saved and undone like any.

pub(crate) mod route;

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::cables::{self, Authored, Cables, Observation};
use lince_ailuros_project::session::Session;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::prototype::Cable;

use crate::driver::ailuros_project::{Castle, Shared, caption, group, value};

fn field(w: &mut World, row: NodeIdx, name: &str, initial: &str, width: f32) -> NodeIdx {
    let column = look::column(w, row, 2.);
    caption(w, column, name);
    look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        initial,
        400,
    )
}

fn record(session: &Session) -> Result<Cables, String> {
    Cables::read(session.bytes_of(cables::PATH)).map_err(|e| e.to_string())
}

fn write(shared: &Shared, cables: &Cables, what: &str) -> Result<(), String> {
    let bytes = cables.write().map_err(|e| e.to_string())?;
    super::super::power::stage(&mut shared.session.borrow_mut(), cables::PATH, bytes, what)
}

/// `Author cable` from the typed fields.
pub(crate) fn author_in(
    session: &Session,
    [id, face, from, to, length_mm, shield, cavities]: [&str; 7],
) -> Result<Cables, String> {
    let mut cables = record(session)?;
    let millimetres: f64 = length_mm
        .trim()
        .parse()
        .map_err(|_| format!("{length_mm:?} is not a length in mm"))?;
    if !(millimetres.is_finite() && millimetres > 0.) {
        return Err("a cable's length is above zero".to_owned());
    }
    let shield = match shield.trim().to_ascii_lowercase().as_str() {
        "yes" | "y" | "shielded" | "true" => true,
        "no" | "n" | "" | "false" => false,
        other => return Err(format!("Shield is yes or no, not {other:?}")),
    };
    let authored = Authored {
        ends: [from.trim().to_owned(), to.trim().to_owned()],
        cable: Cable {
            face: face.trim().to_owned(),
            cavities: cables::parse_cavities(cavities).map_err(|e| e.to_string())?,
            length_nm: (millimetres * 1e6).round() as i64,
            shield,
        },
    };
    cables.author(id, authored).map_err(|e| e.to_string())?;
    Ok(cables)
}

/// `Record cable reading` from the typed fields: `leg` is `from>to`, `ohms` a number or `open`.
pub(crate) fn observe_in(
    session: &Session,
    [id, serial, leg, ohms]: [&str; 4],
) -> Result<Cables, String> {
    let mut cables = record(session)?;
    let (from, to) = leg
        .trim()
        .split_once('>')
        .ok_or_else(|| format!("{leg:?} is not a leg: write it from>to, such as J5.1>P5.1"))?;
    let ohms = match ohms.trim() {
        "open" => None,
        text => Some(
            text.parse::<f64>()
                .map_err(|_| format!("{text:?} is not a resistance in Ω or open"))?,
        ),
    };
    cables
        .observe(Observation {
            cable: id.trim().to_owned(),
            serial: serial.trim().to_owned(),
            leg: [from.trim().to_owned(), to.trim().to_owned()],
            ohms,
        })
        .map_err(|e| e.to_string())?;
    Ok(cables)
}

/// Every cable's checklist.
pub(crate) fn checklists_text(session: &Session) -> String {
    match record(session) {
        Err(why) => why,
        Ok(cables) if cables.cables.is_empty() => "no cable authored".to_owned(),
        Ok(cables) => cables
            .cables
            .keys()
            .filter_map(|id| cables::checklist_text(&cables, id).ok())
            .collect::<Vec<_>>()
            .join(" | "),
    }
}

/// What 05 routes.
pub(crate) fn harnesses_text(session: &Session) -> String {
    match record(session) {
        Err(why) => why,
        Ok(cables) => {
            let each: Vec<String> = cables::harnesses(&cables)
                .iter()
                .map(|h| {
                    format!(
                        "{}: {} to {}, {} m, {} conductor(s){}",
                        h.id,
                        h.ends[0],
                        h.ends[1],
                        h.length_m,
                        h.conductors,
                        if h.shield { ", shielded" } else { "" }
                    )
                })
                .collect();
            if each.is_empty() {
                "no harness to route".to_owned()
            } else {
                each.join(" · ")
            }
        }
    }
}

pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Cables");
    let row = look::wrap_row(w, section);
    let id = field(w, row, "Cable id", "C1", 50.);
    let face = field(w, row, "Mating face", "J5", 60.);
    let from = field(w, row, "From placement", "", 90.);
    let to = field(w, row, "To placement", "", 90.);
    let length = field(w, row, "Length (mm)", "250", 60.);
    let shield = field(w, row, "Shield", "no", 40.);
    let cavities = field(w, row, "Cavities", "1:J5.1>P5.1; 2:J5.2>P5.2 return 1", 260.);
    {
        let v = view.clone();
        look::button(w, row, "Author cable", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = [id, face, from, to, length, shield, cavities].map(|f| look::field_text(w, f));
            let typed_ref: [&str; 7] = typed.each_ref().map(String::as_str);
            let id_text = typed[0].trim().to_owned();
            // The read borrow ends before the guarded write borrows the session again.
            let authored = author_in(&shared.session.borrow(), typed_ref);
            let said = authored
                .and_then(|cables| write(&shared, &cables, "Author cable"))
                .map(|()| format!("Authored cable {id_text}."));
            shared.changed(w);
            match said {
                Ok(said) | Err(said) => v.say(w, said),
            }
        });
    }
    let row = look::wrap_row(w, section);
    let serial = field(w, row, "Cable serial", "", 90.);
    let leg = field(w, row, "Leg", "J5.1>P5.1", 90.);
    let ohms = field(w, row, "Reading (Ω or open)", "", 70.);
    {
        let v = view.clone();
        look::button(w, row, "Record cable reading", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = [id, serial, leg, ohms].map(|f| look::field_text(w, f));
            let typed_ref: [&str; 4] = typed.each_ref().map(String::as_str);
            let observed = observe_in(&shared.session.borrow(), typed_ref);
            let said = observed
                .and_then(|cables| write(&shared, &cables, "Record cable reading"))
                .map(|()| format!("Kept the reading under {}.", typed[1].trim()));
            shared.changed(w);
            match said {
                Ok(said) | Err(said) => v.say(w, said),
            }
        });
    }
    {
        let v = view.clone();
        value(w, section, "Continuity checklist", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            Arc::from(checklists_text(&shared.session.borrow()).as_str())
        });
    }
    route::controls(w, section, view, id);
    let v = view.clone();
    value(w, section, "Harnesses", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        Arc::from(harnesses_text(&shared.session.borrow()).as_str())
    });
}
