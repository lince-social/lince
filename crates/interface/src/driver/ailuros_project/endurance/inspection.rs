use super::*;
use crate::operations::drafts::shortages::{Unit, Work};
use lince_ailuros_project::ledger::maintenance::{self, Visit};

fn whole(word: &str) -> Result<u64, String> {
    word.parse()
        .map_err(|_| "Use a nonnegative whole number.".into())
}
fn optional(word: &str) -> Result<Option<f64>, String> {
    (!word.is_empty()).then(|| forms::number(word)).transpose()
}
fn visit(
    s: &Session,
    [
        id,
        serial,
        instant,
        material,
        mount,
        inspection,
        repair,
        down,
        capacity,
        cycles,
        loss,
        drift,
        unit,
    ]: [String; 13],
) -> Result<Visit, String> {
    let (installation, from) = maintenance::fitting(s, &serial)?;
    if drift.is_empty() != unit.is_empty() {
        return Err("Give both drift and its unit or leave both blank.".into());
    }
    let at = super::super::units::when(&instant)?;
    if at > super::super::units::when("")? {
        return Err("Record a completed inspection, not a forecast.".into());
    }
    Ok(Visit {
        id,
        serial,
        installation,
        from,
        at,
        material,
        mount,
        inspection,
        repair: (!repair.is_empty()).then_some(repair),
        downtime_s: whole(&down)?,
        capacity_wh: optional(&capacity)?,
        connector_cycles: (!cycles.is_empty()).then(|| whole(&cycles)).transpose()?,
        surface_loss_mm: optional(&loss)?,
        drift: optional(&drift)?.map(|v| (v, unit)),
    })
}
fn need(
    s: &Session,
    id: &str,
    [
        job,
        minutes,
        available,
        component,
        pieces,
        stock,
        record,
        parts_record,
    ]: [String; 8],
) -> Result<Work, String> {
    let (v, digest) = maintenance::read(s, id)?;
    campaign::label("repair task", &job)?;
    let (pieces, stock, minutes, available) = (
        whole(&pieces)?,
        whole(&stock)?,
        whole(&minutes)?,
        whole(&available)?,
    );
    if pieces <= stock && minutes <= available {
        return Err("Stock and labor already cover this finding.".into());
    }
    if pieces > 0 {
        campaign::label("required component", &component)?
    }
    let mut work = Work::takeoff(
        format!("{} · {} · {digest}", v.id, v.installation),
        format!("{} for {}", component, v.serial),
        (pieces, stock),
        format!("{} · {} · {job}", v.serial, v.inspection),
        (minutes, available),
    );
    if pieces == 0 {
        work.needs.remove(&Unit::Piece);
    }
    if !record.is_empty() {
        work.link(Unit::Minute, Some(record))?
    }
    if !parts_record.is_empty() {
        work.link(Unit::Piece, Some(parts_record))?
    }
    work.describe()?;
    Ok(work)
}
fn needs(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, id: NodeIdx) {
    section(w, panel, v, "Service Needs", move |w, panel, v| {
        caption(
            w,
            panel,
            "Use the recorded inspection name above. Link existing Need Records if available. Drafts do not reserve resources or post inventory.",
        );
        let input = fields(
            w,
            panel,
            [
                ("Service task", "", 190.),
                ("Minutes required", "", 105.),
                ("Minutes available", "0", 105.),
                ("Replacement part", "", 150.),
                ("Pieces needed", "0", 94.),
                ("Pieces on hand", "0", 94.),
                ("Labor Need Record", "", 160.),
                ("Part Need Record", "", 160.),
            ],
        );
        let row = look::wrap_row(w, panel);
        action(w, row, v, "Draft service Needs", move |w, s| {
            let id = string(w, id);
            let work = need(s, &id, values(w, input))?;
            let key = Key::new("service-needs", &id)?;
            if s.bytes_of(&key.path()).is_some() {
                let old = key.read::<Work>(s)?;
                if old.needs.values().any(|v| !v.proposals.is_empty()) {
                    return Err("Review outstanding contributions before changing the Need.".into());
                }
            }
            let preview = s.preview(&key.edit(&work)?).map_err(|e| e.to_string())?;
            s.apply(preview).map_err(|e| e.to_string())?;
            Ok(work.describe()?.join("\n"))
        });
        show(w, panel, v, "Needs from inspection", move |w, s| {
            let id = string(w, id);
            let work = Key::new("service-needs", &id)?.read::<Work>(s)?;
            let (v, digest) = maintenance::read(s, &id)?;
            if work.source != format!("{} · {} · {digest}", v.id, v.installation) {
                return Err("Review the changed inspection before planning service.".into());
            }
            Ok(format!("{}\n{}", v.line(), work.describe()?.join("\n")))
        });
    })
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    section(w, body, v, "Maintenance and inspection", |w, panel, v| {
        caption(
            w,
            panel,
            "Inspect while fitted, including during power down. Record only observed quantities. Leave unknown measurements empty. Service time ends at the observation, in Unix seconds. Blank uses now.",
        );
        let entry = fields(
            w,
            panel,
            [
                ("Inspection name", "", 130.),
                ("Fitted serial", "", 125.),
                ("Observed at s", "", 128.),
                ("Material revision", "", 145.),
                ("Mount revision", "", 145.),
                ("Inspection finding", "", 255.),
                ("Completed repair", "", 240.),
                ("Service time s", "0", 115.),
                ("Capacity Wh", "", 95.),
                ("Connector cycles", "", 110.),
                ("Surface loss mm", "", 115.),
                ("Signed drift", "", 95.),
                ("Drift unit", "", 78.),
            ],
        );
        let row = look::wrap_row(w, panel);
        action(w, row, v, "Keep inspection", move |w, s| {
            visit(s, values(w, entry))?.record(s)
        });
        show(w, panel, v, "Inspection by name", move |w, s| {
            Ok(maintenance::read(s, &string(w, entry[0]))?.0.line())
        });
        needs(w, panel, v, entry[0]);
        show(
            w,
            panel,
            v,
            "Lifetime and service by material and mount",
            |_, s| maintenance::comparison(s),
        );
    })
}
