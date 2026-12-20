//! Follow the last guard-accepted board change by footprint UUID. Preserve
//! the old landing readings. No cable edit, firmware action or rerun is
//! implied by asking for the comparison.
use super::super::routing;
use super::*;
use crate::driver::ailuros_project::{firmware, studies::records};
use lince_ailuros::firmware as fw;
use lince_ailuros_project::{
    acceptance::campaign::{self, Plan},
    cables::{self, Cables},
    requirements::{self, Requirements},
    session::SourceEdit,
};

fn cable(
    s: &Session,
    o: &Opening,
    p: &Plug,
    old: [i64; 2],
    new: [i64; 2],
) -> Result<String, String> {
    let cables = Cables::read(s.bytes_of(cables::PATH)).map_err(|e| e.to_string())?;
    let mut lines = Vec::new();
    for h in cables::harnesses(&cables) {
        for (i, end) in h.ends.iter().enumerate() {
            if end != &o.occurrence && end != &p.reference && end != &p.uuid {
                continue;
            }
            let text = routing::read(s)
                .and_then(|mut r| r.moved_plug(s, &h.id, i, &p.board, old, new))
                .unwrap_or_else(|e| format!("route unresolved · {e}"));
            let measurements = cables
                .observations
                .iter()
                .filter(|v| v.cable == h.id)
                .count();
            lines.push(format!(
                "{} · {:?} · {:.3} mm · {} conductors · {measurements} prior readings · {text}",
                h.id,
                h.ends,
                h.length_m * 1000.,
                h.conductors
            ))
        }
    }
    if lines.is_empty() {
        return Err(format!(
            "No cable end resolves to {}. Check the harness and strain relief.",
            o.occurrence
        ));
    }
    Ok(lines.join("\n"))
}

fn firmware_paths(
    s: &Session,
    old: &BTreeSet<String>,
    new: &BTreeSet<String>,
) -> Result<String, String> {
    let controllers = fw::Controllers::read(s.bytes_of(fw::PATH))?;
    let mut lines = vec![];
    for controller in controllers.all() {
        let path = controller.path("pins.json");
        let pins = match firmware::target_and_pins(s, controller) {
            Ok((_, _, pins)) => pins,
            Err(why) => {
                lines.push(format!("{path} · unresolved · {why}"));
                continue;
            }
        };
        for (signal, pin) in pins.by_signal {
            let Some(net) = pin.net else { continue };
            let state = match (old.contains(&net), new.contains(&net)) {
                (true, true) => {
                    "logical map retained · recheck physical timing and electrical limits"
                }
                (true, false) => "connection lost · review pin assignment",
                (false, true) => "new connection · review role and assignment",
                _ => continue,
            };
            lines.push(format!(
                "{path} · {} · {signal} GPIO{} · {net} · {state}",
                controller.placement, pin.gpio
            ))
        }
    }
    if lines.is_empty() {
        return Err(
            "No mapped controller net at this connector. Firmware path remains unverified.".into(),
        );
    }
    Ok(lines.join("\n"))
}
fn trial(s: &Session, board: &str, p: &Plan, lines: &mut Vec<String>) {
    let Some(hash) = p.build.inputs.get(board) else {
        return;
    };
    let state = if p.build.current(s).is_ok() {
        "current inputs"
    } else {
        "historical · repeat on changed build"
    };
    lines.push(format!(
        "Trial {} · {} · {} · {} · board {hash} · {state}",
        p.id, p.rule.quantity, p.build.configuration, p.build.revision
    ))
}
fn evidence(s: &Session, p: &Plug, edit: &SourceEdit<'_>) -> Result<String, String> {
    let mut lines = Vec::new();
    let stale = s.stale_results().into_iter().collect::<BTreeSet<_>>();
    for t in &edit.dependents {
        let state = if stale.contains(t) {
            "stale"
        } else {
            "review inputs"
        };
        lines.push(format!("{t} · {state}"));
        for (result, e) in s.results_of(t) {
            let state = match s.inspect_result(&result) {
                Ok(i)
                    if i.current
                        && i.moved.is_empty()
                        && i.changed_fields.is_empty()
                        && i.stale_inputs.is_empty() =>
                {
                    "current"
                }
                Ok(_) => "historical",
                Err(_) => "unresolved",
            };
            let source = e
                .read
                .get(&p.board)
                .map(String::as_str)
                .unwrap_or("through consuming result or selected field");
            lines.push(format!(
                "{result} · generation {} · {state} · {source}",
                e.generation.0
            ));
        }
    }
    let req =
        Requirements::read_or_empty(s.bytes_of(requirements::PATH)).map_err(|e| e.to_string())?;
    for r in &req.requirements {
        if r.traces.iter().any(|trace| trace.object.path()==Some(p.board.as_str())
            || matches!(&trace.object.key,ObjectKey::BoardPad{board,footprint,..} if board==&p.board && footprint==&p.uuid)
            || edit.dependents.contains(&trace.object) || edit.applied.changed.contains(&trace.object)) {
            lines.push(format!("Recheck {}",r.line()));
            for a in &r.traces{lines.push(format!("{} → {}",a.kind.word(),a.object))}
        }
    }
    for key in campaign::ids(s, campaign::PLANS) {
        match campaign::plan(s, key) {
            Ok((plan, _)) => trial(s, &p.board, &plan, &mut lines),
            Err(e) => lines.push(format!("{key} · unresolved trial · {e}")),
        }
    }
    for key in campaign::ids(s, campaign::RUNS) {
        match campaign::observation(s, key) {
            Ok((run, plan)) if plan.build.inputs.contains_key(&p.board) => {
                let decision = campaign::decide(&plan, Some(&run));
                lines.push(format!(
                    "Recorded {key} for {} · {} · {} · retained against {}",
                    plan.id,
                    run.instrument,
                    decision.summary(&plan),
                    plan.build.revision
                ))
            }
            Ok(_) => (),
            Err(e) => lines.push(format!("{key} · unresolved observation · {e}")),
        }
    }
    if lines.is_empty() {
        lines.push(
            "No linked check or trial. Record a requirement and frozen trial for this board."
                .into(),
        )
    }
    Ok(lines.join("\n"))
}

pub(super) fn trace(s: &Session) -> Result<String, String> {
    let o = opening_of(s)?;
    let p = plug_of(s, &o)?;
    let change = s.last_edit(&p.board)?;
    let previous = change
        .before
        .ok_or("The board was added. Move the bound plug to compare two positions.")?;
    let name = p
        .board
        .strip_prefix(ELECTRONICS)
        .ok_or("Use a project board.")?;
    let before = BoardFile::parse(name, &previous.bytes)?;
    let after = BoardFile::parse(name, &change.after.bytes)?;
    let a = before
        .placement(&p.uuid)
        .ok_or("This UUID is new. Review the replacement binding.")?;
    let b = after
        .placement(&p.uuid)
        .ok_or("Review the changed footprint.")?;
    if a.at == b.at && a.rotation_mdeg == b.rotation_mdeg && a.side == b.side && a.nets == b.nets {
        return Err(format!(
            "The last board edit left {} in place with the same pad assignments.",
            p.reference
        ));
    }
    let prior = change
        .prior(opening::PATH)
        .ok_or("No opening existed before the move.")?;
    let prior = opening::read(&prior.bytes).map_err(|e| e.to_string())?;
    if prior.occurrence != o.occurrence
        || prior.port != o.port
        || prior.frame != "board-top"
        || o.frame != "board-top"
    {
        return Err("Reconcile the connector and board frame before comparing openings.".into());
    }
    let old_x = a.at[0] as f64 / 1e6;
    let mut lines = vec![
        format!(
            "{} · {} · generation {} · {} → {}",
            p.reference, p.board, change.applied.generation.0, previous.digest, change.after.digest
        ),
        format!(
            "{} · {:?} → {:?} nm · {} → {} m° · {:?} → {:?}",
            p.uuid, a.at, b.at, a.rotation_mdeg, b.rotation_mdeg, a.side, b.side
        ),
    ];
    if a.rotation_mdeg != b.rotation_mdeg || a.side != b.side {
        lines
            .push("Cutout and cable require a new entry direction. Review plug orientation.".into())
    } else {
        for (wall, label) in [(Wall::Left, "left"), (Wall::Right, "right")] {
            let from = gap(&prior, old_x, wall);
            let moved = gap(&prior, p.x_mm, wall);
            let current = gap(&o, p.x_mm, wall);
            lines.push(format!(
                "Cutout {label} · {} → {} {} · now {} {}",
                signed(from.gap_mm),
                signed(moved.gap_mm),
                verdict(&moved),
                signed(current.gap_mm),
                verdict(&current)
            ))
        }
        lines.push(format!(
            "Cable · {}",
            cable(s, &o, &p, a.at, b.at).unwrap_or_else(|why| why)
        ))
    }
    let old = a.nets.values().cloned().collect::<BTreeSet<_>>();
    let new = b.nets.values().cloned().collect::<BTreeSet<_>>();
    let describe =
        |board: &BoardFile| terminals_of(board).unwrap_or_else(|why| format!("unresolved · {why}"));
    let was = describe(&before);
    let now = describe(&after);
    lines.push(format!("Copper before · {was}\nCopper now · {now}"));
    for number in a.nets.keys().chain(b.nets.keys()).collect::<BTreeSet<_>>() {
        let key = PadRef {
            footprint: p.uuid.clone(),
            pad: number.clone(),
        };
        let pos = |file: &BoardFile| {
            file.pad_position(&key)
                .map(|xy| format!("{xy:?} nm"))
                .unwrap_or_else(|| "absent".into())
        };
        lines.push(format!(
            "{}.{} · {} → {} · {} → {}",
            p.reference,
            number,
            a.nets.get(number).map_or("no net", String::as_str),
            b.nets.get(number).map_or("no net", String::as_str),
            pos(&before),
            pos(&after)
        ))
    }
    lines.push(format!(
        "Firmware · {}",
        firmware_paths(s, &old, &new).unwrap_or_else(|why| why)
    ));
    lines.push(format!(
        "Checks and prior evidence · {}",
        evidence(s, &p, &change).unwrap_or_else(|why| why)
    ));
    if let Some(accepted) = s.exported() {
        lines.push(format!("Last accepted archive · {accepted} · use Check destination to reconcile an interrupted save."))
    }
    Ok(lines.join("\n"))
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    records::section(w, body, v, "Trace connector change", |w, panel, v| {
        records::show(w, panel, v, "Connector edit impact", |_, s| trace(s));
    })
}
