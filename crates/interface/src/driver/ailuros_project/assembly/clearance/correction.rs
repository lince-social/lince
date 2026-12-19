//! Follow an obstruction to its board pad. Compare a housing edit or a board move on a
//! private copy, then submit just that owner's edit if the same inputs are still current.

use super::super::super::board;
use super::*;
use lince_ailuros_project::{
    Generation, ProjectId,
    objects::{Discipline, ObjectRef},
};
use lince_ecad::kicad::{edit, frame, mm_to_nm, pour};
use std::cell::RefCell;

fn layout(session: &Session, plug: &Plug) -> Result<BoardFile, String> {
    let bytes = session
        .bytes_of(&plug.board)
        .ok_or("the bound board is missing")?;
    BoardFile::parse(&plug.board[ELECTRONICS.len()..], bytes)
}

/// Resolve the pad by identity, even if the reference was renamed. Do not pick an arbitrary
/// pad when the saved binding has gone stale.
pub(super) fn select_plug(session: &Session) -> Result<ObjectRef, String> {
    let opening = opening_of(session)?;
    let plug = plug_of(session, &opening)?;
    let (set, _) = bindings_of(session)?;
    let binding = set
        .get(&opening.occurrence, &opening.port)
        .ok_or("the plug has no binding")?;
    let board = layout(session, &plug)?;
    let part = board
        .placement(&plug.uuid)
        .ok_or("the bound footprint is missing")?;
    let pad = if binding.pad_uuids.is_empty() {
        let pin = binding
            .pin
            .as_deref()
            .ok_or("bind the plug to a pin first")?;
        part.footprint
            .pad(pin)
            .ok_or("the bound pin has no matching pad")?
    } else {
        let mut pads = binding.pad_uuids.iter().map(|uuid| {
            part.footprint
                .pads
                .iter()
                .find(|p| p.uuid.as_ref() == Some(uuid))
                .ok_or_else(|| format!("the bound pad {uuid} is missing. Review the binding"))
        });
        let first = pads.next().ok_or("bind a pad first")??;
        for pad in pads {
            if pad?.number != first.number {
                return Err("the bound pads have different numbers. Review the binding".into());
            }
        }
        first
    };
    ObjectRef::new(
        session.project().clone(),
        Vec::new(),
        Discipline::Electronics,
        ObjectKey::BoardPad {
            board: plug.board,
            footprint: plug.uuid,
            pad: pad.number.clone(),
        },
    )
    .map_err(|e| e.to_string())
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Owner {
    Board,
    Housing,
}

pub(super) struct Proposal {
    project: ProjectId,
    generation: Generation,
    inputs: BTreeMap<String, String>,
    fields: [String; 3],
    pub(super) text: String,
    edit: Edit,
}

impl Proposal {
    pub(super) fn current(&self, session: &Session) -> Result<(), String> {
        if self.project != *session.project()
            || self.generation != session.generation()
            || self.inputs != session.read_set()
        {
            return Err("The project changed. Preview the correction again.".into());
        }
        Ok(())
    }

    pub(super) fn publish(self, session: &Session, fields: [&str; 3]) -> Result<Edit, String> {
        self.current(session)?;
        if self.fields.each_ref().map(String::as_str) != fields {
            return Err("The correction inputs changed. Preview the correction again.".into());
        }
        Ok(self.edit)
    }
}

/// Compare physical groups by footprint UUID and pad number, not by printed reference.
fn partition(file: &BoardFile) -> Result<BTreeSet<(BTreeSet<PadRef>, BTreeSet<String>)>, String> {
    Ok(file
        .islands()?
        .into_iter()
        .filter(|i| !i.pads.is_empty())
        .map(|i| (i.pads, i.nets))
        .collect())
}

fn move_plug(file: &BoardFile, plug: &Plug, x: &str) -> Result<(Edit, f64), String> {
    let name = &plug.board[ELECTRONICS.len()..];
    let part = file
        .placement(&plug.uuid)
        .ok_or("the bound footprint is missing")?;
    if part.locked {
        return Err(format!(
            "{} is locked. Unlock the footprint or correct the housing.",
            plug.reference
        ));
    }
    let reference = part
        .reference()
        .ok_or("the footprint needs a reference before moving it")?;
    if file
        .placements()
        .iter()
        .filter(|p| p.reference() == Some(reference))
        .count()
        != 1
    {
        return Err(format!(
            "more than one footprint uses {reference}. Repair the references first"
        ));
    }
    let to = [
        mm_to_nm(x.trim().trim_end_matches("mm").trim(), "Corrected centre x")?,
        part.at[1],
    ];
    if to == part.at {
        return Err("the plug is already at that position".into());
    }
    let edits = board::move_part(file, name, reference, to)?;
    let edits = pour::with_refill(file, name, edits, board::ROUTER.edge)?;
    let mut files = BTreeMap::from([(name.to_owned(), file.source().clone())]);
    let staged = edit::apply(&mut files, &edits)?;
    let bytes = staged
        .bytes
        .get(name)
        .ok_or("the board edit staged no layout")?;
    let moved = BoardFile::parse(name, bytes)?;
    let after = moved
        .placement(&plug.uuid)
        .ok_or("the correction lost the bound footprint")?;
    let frame = frame::frame(&moved)?;
    if after
        .footprint
        .pads
        .iter()
        .any(|pad| !frame.on_board(after.pad_at(pad)))
    {
        return Err("the correction puts a pad outside the board or in a cutout".into());
    }
    let copper = moved.copper_layers();
    for area in moved.zones() {
        let Some(rule) = area.keepout else { continue };
        let layers = area.copper_layers(&copper);
        let outline = frame::Contour {
            points: area.outline.clone(),
            items: Vec::new(),
        };
        if (rule.footprints && layers.contains(&after.layer) && outline.contains(after.at))
            || (rule.pads
                && after.footprint.pads.iter().any(|pad| {
                    pad.copper_layers(&copper)
                        .iter()
                        .any(|layer| layers.contains(layer))
                        && outline.contains(after.pad_at(pad))
                }))
        {
            return Err(format!("the correction enters keepout {}", area.uuid));
        }
    }
    if partition(file)? != partition(&moved)? {
        return Err(
            "the correction changes connected terminals. Repair the routing in Board first".into(),
        );
    }
    Ok((
        Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
        after.at[0] as f64 / 1e6,
    ))
}

pub(super) fn preview(
    session: &Session,
    owner: Owner,
    fields: [&str; 3],
) -> Result<Proposal, String> {
    let [x, limit, offset] = fields;
    let limit = mm_to_nm(
        limit.trim().trim_end_matches("mm").trim(),
        "Combined gap limit",
    )?;
    if limit < 0 {
        return Err("give the combined gap limit as a nonnegative distance".into());
    }
    let limit = limit as f64 / 1e6;
    let offset = mm_to_nm(
        offset.trim().trim_end_matches("mm").trim(),
        "Entry offset x",
    )? as f64
        / 1e6;
    let mut opening = opening_of(session)?;
    if opening.frame != "board-top" {
        return Err(format!(
            "the opening uses {}. A board-top transform is needed",
            opening.frame
        ));
    }
    let plug = plug_of(session, &opening)?;
    let file = layout(session, &plug)?;
    let (edit, path, centre) = match owner {
        Owner::Board => {
            select_plug(session)?;
            let (edit, centre) = move_plug(&file, &plug, x)?;
            (edit, plug.board.as_str(), centre)
        }
        Owner::Housing => {
            let original = opening.opening_centre_x_mm;
            let bytes = edited(
                session.bytes_of(opening::PATH),
                &Typed {
                    centre: x.into(),
                    ..Typed::default()
                },
            )?;
            opening = opening::read(&bytes).map_err(|e| e.to_string())?;
            if original == opening.opening_centre_x_mm {
                return Err("enter a new centre x for the opening".into());
            }
            (
                Edit::Source {
                    path: opening::PATH.into(),
                    bytes,
                },
                opening::PATH,
                plug.x_mm,
            )
        }
    };
    // A plug beyond the outer edge of a finite wall is clear of the wall but outside the
    // opening. Keep the inner faces in order before measuring their distances.
    let half_room = (opening.opening_width_mm - opening.plug_width_mm) / 2.;
    if (centre - opening.opening_centre_x_mm).abs() >= half_room {
        return Err(format!("{path} · both walls need positive clearance"));
    }
    let left = gap(&opening, centre, Wall::Left).with_limits(limit);
    let right = gap(&opening, centre, Wall::Right).with_limits(limit);
    // In this board-top model each inner face is straight. During straight insertion
    // each gap varies linearly with lateral offset, so its minimum is at one end.
    let worst = (left.gap_mm + offset.min(0.)).min(right.gap_mm - offset.max(0.));
    let bound = left.bound_mm.max(right.bound_mm);
    let rounding = 8. * f64::EPSILON * (1. + centre.abs() + opening.opening_width_mm);
    let (lo, hi) = (worst - bound, worst + bound);
    let verdict = if lo > rounding {
        "clear"
    } else if hi < -rounding {
        "interference"
    } else {
        "unresolved, refine the fit"
    };
    let text = format!(
        "{path} · {} x {} mm · opening x {} mm · left {} · right {} · straight insertion from offset {} · minimum gap {} to {} · {verdict} · copper groups unchanged",
        plug.reference,
        model::mm(centre),
        model::mm(opening.opening_centre_x_mm),
        signed(left.gap_mm),
        signed(right.gap_mm),
        signed(offset),
        signed(lo),
        signed(hi),
    );
    if lo <= rounding {
        return Err(format!("{text} · both walls need positive clearance"));
    }
    Ok(Proposal {
        project: session.project().clone(),
        generation: session.generation(),
        inputs: session.read_set(),
        fields: fields.map(str::to_owned),
        text,
        edit,
    })
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let v = view.clone();
    look::button(w, row, "Select plug footprint", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let picked = select_plug(&shared.session.borrow());
        match picked {
            Err(why) => v.say(w, format!("Select plug footprint: {why}")),
            Ok(object) => {
                let text = format!("Selected the plug in Board · {}", object.key);
                shared.select(w, Some(object));
                v.say(w, text);
            }
        }
    });
    super::super::caption(
        w,
        section,
        "Straight insertion in mm · include both parts’ tolerances in the gap limit. Zero checks nominal fit only.",
    );
    let row = look::wrap_row(w, section);
    let fields = [
        super::super::field(w, row, "Corrected centre x", "", 80.),
        super::super::field(w, row, "Combined gap limit", "0", 80.),
        super::super::field(w, row, "Entry offset x", "0", 80.),
    ];
    let held = Rc::new(RefCell::new(None::<Proposal>));
    let status = w.signal(Arc::<str>::from("No correction previewed."));
    for (label, owner) in [
        ("Preview board correction", Owner::Board),
        ("Preview housing correction", Owner::Housing),
    ] {
        let v = view.clone();
        let pending = held.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let typed = fields.map(|f| look::field_text(w, f));
            let made = preview(
                &shared.session.borrow(),
                owner,
                typed.each_ref().map(String::as_str),
            );
            let (proposal, text) = match made {
                Ok(proposal) => {
                    let text = proposal.text.clone();
                    (Some(proposal), text)
                }
                Err(why) => (None, format!("Cannot publish · {why}")),
            };
            *pending.borrow_mut() = proposal;
            w.set(status, Arc::from(text));
        });
    }
    let shown = held.clone();
    let v = view.clone();
    value(w, section, "Correction preview", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        let text = w.get(status);
        if let Some(proposal) = shown.borrow().as_ref()
            && let Err(why) = proposal.current(&shared.session.borrow())
        {
            return Arc::from(why);
        }
        text
    });
    let v = view.clone();
    look::button(w, row, "Publish correction", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let Some(proposal) = held.borrow_mut().take() else {
            return v.say(w, "Preview a correction with positive clearance first.");
        };
        w.set(status, Arc::from("No correction previewed."));
        let typed = fields.map(|f| look::field_text(w, f));
        let checked = proposal.publish(
            &shared.session.borrow(),
            typed.each_ref().map(String::as_str),
        );
        match checked {
            Ok(edit) => apply_edit(w, &v, &shared, "Publish correction", edit),
            Err(why) => v.say(w, why),
        }
    });
}
