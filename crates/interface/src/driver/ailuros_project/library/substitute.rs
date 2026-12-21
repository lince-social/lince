//! Compare and approve one set of exact substitutions. The original
//! component records and installed/released configurations are immutable.
use super::super::{apply_edit, studies};
use super::ratings::{self, Snapshot};
use super::*;
use lince_ailuros_project::{
    bindings,
    session::{Session, sha256_hex},
};
use lince_ecad::{
    catalogue::component::{Assessment, Record},
    kicad::{
        board::BoardFile,
        circuit::SheetPart,
        component as parts,
        edit::{self as codec, Change, Edit as ChangeOne, Target},
        sexpr::Source,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

type Fields = [String; 4];
const ASSETS: [&str; 5] = ["part", "symbol", "footprint", "solid", "simulation"];
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    schema: String,
    id: String,
    from: Record,
    original_code: String,
    to: Record,
    order: String,
    selection: Vec<String>,
    review: Assessment,
    impact: Vec<String>,
    /// Pin all bytes on which the decision was based, including the physical
    /// configuration at the time of the design change.
    revision: String,
    previous: BTreeMap<String, String>,
    reviewed: Vec<String>,
}
struct Proposal {
    decision: Decision,
    changes: Vec<ChangeOne>,
}
fn file(id: &str) -> Result<String, String> {
    studies::name(id)?;
    Ok(format!("electronics/components/{id}.substitution.json"))
}
impl Proposal {
    fn edit(&self) -> Result<Edit, String> {
        if !self.decision.review.blocked.is_empty() {
            return Err(self.decision.review.blocked.join(" · "));
        }
        let mut edits = self
            .changes
            .iter()
            .cloned()
            .map(Edit::Sheet)
            .collect::<Vec<_>>();
        edits.push(Edit::Source {
            path: file(&self.decision.id)?,
            bytes: serde_json::to_vec_pretty(&self.decision).map_err(|e| e.to_string())?,
        });
        Ok(Edit::Batch(edits))
    }
    fn text(&self) -> String {
        let d = &self.decision;
        let mut lines = vec![format!(
            "{} {} → {} {} · {}",
            d.from.id,
            d.original_code,
            d.to.id,
            d.order,
            d.selection.join(", ")
        )];
        lines.extend(
            d.review
                .part
                .iter()
                .chain(&d.review.assets)
                .chain(&d.impact)
                .cloned(),
        );
        if !d.review.blocked.is_empty() {
            lines.push(format!("Cannot apply · {}", d.review.blocked.join(" · ")))
        }
        lines.join(" | ")
    }
}
fn pin_map(s: &Snapshot) -> BTreeMap<(u32, String), ([i64; 2], String, String)> {
    s.symbol
        .pins
        .iter()
        .map(|p| {
            (
                (p.unit, p.number.clone()),
                (p.at, p.electrical.name().to_owned(), p.name.clone()),
            )
        })
        .collect()
}
fn compare_parts(review: &mut Assessment, a: &Snapshot, b: &Snapshot) {
    if pin_map(a) != pin_map(b) {
        review.blocked.push("Pin number, function, unit or wire anchor changed. Remap and recheck before substitution".into())
    }
    let association = |s: &Snapshot| {
        s.part
            .terminals
            .values()
            .map(|t| {
                let mut pins = t
                    .symbol_pins()
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                pins.sort();
                let mut pads = t.pads().into_iter().map(str::to_owned).collect::<Vec<_>>();
                pads.sort();
                (pins, pads, t.unused)
            })
            .collect::<BTreeSet<_>>()
    };
    if association(a) != association(b) {
        review
            .blocked
            .push("Pin to package contact mapping changed".into())
    }
    let lands = |s: &Snapshot| {
        s.part
            .terminals
            .values()
            .flat_map(|t| t.contacts())
            .map(|p| {
                (
                    p.pad.to_owned(),
                    (
                        p.offset,
                        p.land.clone(),
                        p.hole.clone(),
                        p.layers.clone(),
                        p.rotation_mdeg,
                    ),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    let (left, right) = (lands(a), lands(b));
    for (n, p) in &left {
        if right.get(n) != Some(p) {
            review.blocked.push(format!(
                "Pad {n} fit differs · {p:?} → {:?}. Route and check the new land pattern",
                right.get(n)
            ))
        }
    }
    if left == right {
        review.part.push(format!(
            "{} pad or lead geometries and drills match",
            left.len()
        ))
    }
    if a.footprint.is_empty() != b.footprint.is_empty() {
        review
            .blocked
            .push("Leads and a board footprint need separate placement review".into())
    }
    review
        .part
        .push(format!("Model coverage · {} → {}", a.analysis, b.analysis))
}
fn choose<'a>(
    parts: &'a [SheetPart],
    project: &ProjectSheet,
    from: &str,
    raw: &str,
) -> Result<Vec<&'a SheetPart>, String> {
    let mut chosen = BTreeSet::new();
    for selector in raw.split(',').map(str::trim) {
        if selector.is_empty() {
            return Err("Choose a reference, a sheet file or a full instance path".into());
        }
        let matching = parts
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                p.symbol == from
                    && (selector == p.reference
                        || project.instance_path(selector) == p.path
                        || p.pins.values().any(|pin| {
                            project
                                .at(&pin.path)
                                .is_some_and(|file| file.source().file() == selector)
                        }))
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if matching.is_empty() {
            return Err(format!("No placement of {from} matches {selector}"));
        }
        if matching.len() > 1 && !selector.ends_with(".kicad_sch") {
            return Err(format!(
                "{selector} is ambiguous. Give the sheet instance path"
            ));
        }
        chosen.extend(matching);
    }
    let identity = |pin: &lince_ecad::kicad::sheet::PinId| {
        (
            project.at(&pin.path).map(|s| s.source().file()),
            pin.symbol.clone(),
        )
    };
    let mut ids = BTreeSet::new();
    for &i in &chosen {
        ids.extend(parts[i].pins.values().map(identity))
    }
    for (i, part) in parts.iter().enumerate() {
        if !chosen.contains(&i) && part.pins.values().any(|p| ids.contains(&identity(p))) {
            return Err(format!(
                "The same sheet also supplies {} ({}). Fork that sheet for an independent change or select the whole file",
                part.reference, part.path
            ));
        }
    }
    Ok(chosen.into_iter().map(|i| &parts[i]).collect())
}

fn board_changes(
    sheet: &ProjectSheet,
    files: &BTreeMap<String, Vec<u8>>,
    selected: &[&SheetPart],
    new: &Snapshot,
    review: &mut Assessment,
    notes: &mut Vec<String>,
    changes: &mut Vec<ChangeOne>,
) -> Result<(), String> {
    for (name, bytes) in files
        .iter()
        .filter(|(name, _)| name.ends_with(".kicad_pcb"))
    {
        let board = BoardFile::parse(name, bytes)?;
        for p in board.placements() {
            let Some(part) = selected.iter().find(|part| {
                p.path.as_deref().map(|v| sheet.instance_path(v)) == Some(part.path.as_str())
                    || (p.path.is_none() && p.reference() == Some(&part.reference))
            }) else {
                continue;
            };
            notes.push(format!(
                "Board {name} · {} {} · at {:?} nm on {:?} · pads {:?}",
                part.reference, p.uuid, p.at, p.side, p.nets
            ));
            if p.lib_id != part.footprint || p.reference() != Some(part.reference.as_str()) {
                review.blocked.push(format!(
                    "{} has diverged from the sheet. Reconcile the board first",
                    part.reference
                ));
            }
            if p.lib_id == new.footprint {
                continue;
            }
            if p.locked || p.path.is_none() || new.footprint.is_empty() {
                review.blocked.push(format!(
                    "Cannot refit an unbound, locked or lead-only package at {}",
                    part.reference
                ));
                continue;
            }
            let (file, _) = parts::local_footprint(files, &new.footprint)?;
            let text = String::from_utf8(files[&file].clone()).map_err(|e| e.to_string())?;
            changes.push(ChangeOne {
                file: name.clone(),
                target: Target::Placement {
                    uuid: p.uuid.clone(),
                },
                change: Change::Refit {
                    expected: p.lib_id.clone(),
                    lib_id: new.footprint.clone(),
                    text,
                },
            })
        }
    }
    Ok(())
}

fn verify(
    files: &BTreeMap<String, Vec<u8>>,
    before: &ProjectSheet,
    changes: &[ChangeOne],
) -> Result<(), String> {
    let mut sources = files
        .iter()
        .filter(|(f, _)| {
            [
                ".kicad_sch",
                ".kicad_pcb",
                ".kicad_mod",
                ".kicad_sym",
                "sym-lib-table",
                "fp-lib-table",
            ]
            .iter()
            .any(|suffix| f.ends_with(suffix))
        })
        .map(|(f, b)| Source::parse(f, b).map(|doc| (f.clone(), doc)))
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let result = codec::apply(&mut sources, changes)?;
    let mut updated = files.clone();
    for (path, data) in result.bytes {
        if path.ends_with(".kicad_pcb") {
            let a = BoardFile::parse(&path, &files[&path])?;
            let b = BoardFile::parse(&path, &data)?;
            for old in a.placements() {
                let new = b
                    .placements()
                    .iter()
                    .find(|p| p.uuid == old.uuid)
                    .ok_or("Lost placement")?;
                if (old.at, old.side, old.rotation_mdeg, &old.nets, &old.path)
                    != (new.at, new.side, new.rotation_mdeg, &new.nets, &new.path)
                {
                    return Err(format!(
                        "Placement {} changed pose, nets or binding",
                        old.uuid
                    ));
                }
                for pad in &old.footprint.pads {
                    let next = new.footprint.pad(&pad.number).ok_or("Pad disappeared")?;
                    if next.uuid != pad.uuid || old.pad_at(pad) != new.pad_at(next) {
                        return Err(format!("{} lost a routed pad", old.uuid));
                    }
                }
            }
        }
        updated.insert(path, data);
    }
    let after = ProjectSheet::read(&updated)?;
    if before.graph() != after.graph() {
        return Err("Substitution changed the flattened pin partition or net names".into());
    }
    Ok(())
}

fn pick(s: &Session, text: &str) -> Result<(Record, String), String> {
    let fields = text.split_whitespace().collect::<Vec<_>>();
    let [id, code] = fields.as_slice() else {
        return Err("Give a component record and an order code".into());
    };
    let r = ratings::read(s, id)?;
    r.order(code)?;
    Ok((r, code.to_string()))
}
fn related(
    s: &Session,
    selected: &[&SheetPart],
    r: &Record,
    order: &str,
    changes: &[ChangeOne],
    impact: &mut Vec<String>,
) -> Result<(), String> {
    let mut terms = BTreeSet::from([
        r.symbol.clone(),
        r.reference.clone(),
        r.id.clone(),
        order.into(),
    ]);
    let all = bindings::for_sheet(s.sources()).map_err(|e| e.to_string())?;
    for p in selected {
        terms.insert(p.reference.clone());
        terms.insert(p.path.clone());
        for t in p.pins.values() {
            terms.insert(t.symbol.clone());
            terms.insert(format!("{}.{}", p.reference, t.number));
            for b in all.records().filter(|b| {
                b.symbol_uuid.as_deref() == Some(&t.symbol)
                    && b.pin.as_deref() == Some(&t.number)
                    && b.sheet_path.as_ref().is_none_or(|x| x == &t.path)
            }) {
                impact.push(format!(
                    "Pin {}.{} → {}.{} · board {:?} pads {:?}",
                    p.reference, t.number, b.occurrence, b.port, b.board, b.pad_uuids
                ));
                terms.insert(b.occurrence.clone());
                terms.insert(format!("{}.{}", b.occurrence, b.port));
            }
        }
    }
    let mut reached = changes
        .iter()
        .map(|edit| format!("{ELECTRONICS}{}", edit.file))
        .collect::<BTreeSet<_>>();
    terms.extend(reached.iter().cloned());
    let mut listed = BTreeSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for (path, src) in s.sources() {
            if listed.contains(path) {
                continue;
            }
            let group = if path.starts_with("firmware/") {
                "Firmware pins"
            } else if path.starts_with("requirements/")
                || path.starts_with("experiments/")
                || path.starts_with("evidence/")
            {
                "Tests and analyses"
            } else if path.starts_with("assembly/") || path.starts_with("bench/") {
                "Bindings and placements"
            } else if path.contains("bom")
                || path.contains("purchase")
                || path.contains("release")
                || path.contains("production")
                || path.contains("supply")
            {
                "Purchases and releases"
            } else if !src.inputs.is_empty() {
                "Generated outputs"
            } else {
                continue;
            };
            let linked = src.inputs.iter().any(|d| reached.contains(d));
            let references = if src.bytes.len() <= 4 * 1024 * 1024 {
                std::str::from_utf8(&src.bytes)
                    .ok()
                    .map(|body| {
                        body.split(|c: char| {
                            !c.is_alphanumeric() && !matches!(c, '_' | '-' | '.' | ':' | '/')
                        })
                        .filter(|word| terms.contains(*word))
                        .take(24)
                        .collect::<BTreeSet<_>>()
                    })
                    .unwrap_or_default()
            } else {
                BTreeSet::new()
            };
            if linked || !references.is_empty() {
                impact.push(format!(
                    "{group} · {path} · {} {:?}",
                    if linked {
                        "dependent result"
                    } else {
                        "matching references"
                    },
                    references
                ));
                listed.insert(path.clone());
                reached.insert(path.clone());
                changed = true;
            }
        }
    }
    Ok(())
}

fn proposal(s: &Session, [id, source, replacement, scope]: Fields) -> Result<Proposal, String> {
    if s.bytes_of(&file(&id)?).is_some() {
        return Err("Choose a new approval name. Earlier substitutions are retained".into());
    }
    let (from, original_code) = pick(s, &source)?;
    let (to, order) = pick(s, &replacement)?;
    if from.id == to.id && original_code == order {
        return Err("Select a different component revision or order code".into());
    }
    let a = ratings::current(s, &from)?;
    let b = ratings::current(s, &to)?;
    let files = ratings::files(s);
    let sheet = ProjectSheet::read(&files)?;
    let all = sheet.parts()?;
    let selected = choose(&all, &sheet, &from.symbol, &scope)?;
    let mut review = Assessment::compare(&from, &original_code, &to, &order, selected.len())?;
    compare_parts(&mut review, &a, &b);
    let mut changes = vec![];
    let mut done = BTreeSet::new();
    let mut impact = vec![format!(
        "Purchases · {} × {} → {} × {} · saved orders, built heads and physical units retain their original revision",
        selected.len(),
        original_code,
        selected.len(),
        order
    )];
    let mut selection = vec![];
    for p in &selected {
        selection.push(format!("{} {}", p.reference, p.path));
        if p.footprint != a.footprint {
            review.blocked.push(format!(
                "{} has a different land pattern from {}",
                p.reference, from.id
            ))
        }
        for (pin, t) in &p.pins {
            let page = sheet.at(&t.path).ok_or("Missing symbol file")?;
            let owner = page.source().file();
            let net = sheet
                .graph()
                .group_of(t)
                .map(|i| {
                    format!(
                        "net {} · {} connected terminals",
                        sheet.graph().name_of(t).unwrap_or("unnamed"),
                        sheet.graph().groups[i].len()
                    )
                })
                .unwrap_or_else(|| "open".into());
            impact.push(format!("Circuit {owner} · {}.{} · {net}", p.reference, pin));
            if !done.insert((owner, t.symbol.clone())) {
                continue;
            }
            let symbol = page.symbol_by_uuid(&t.symbol).ok_or("Missing symbol")?;
            if let Some((record, code)) = symbol.component_order()?
                && (record != from.id || code != original_code)
            {
                review.blocked.push(format!(
                    "{} uses {record} {code}. Review that original order first",
                    p.reference
                ));
            }
            changes.push(ChangeOne {
                file: owner.to_owned(),
                target: Target::Symbol {
                    uuid: t.symbol.clone(),
                },
                change: Change::Substitute {
                    expected: from.symbol.clone(),
                    lib_id: to.symbol.clone(),
                    footprint: b.footprint.clone(),
                    record: to.id.clone(),
                    order: order.clone(),
                },
            });
        }
    }
    let ids = vec![from.symbol.clone(), to.symbol.clone()];
    for (name, id) in codec::differing_definitions(&files, &ids) {
        if changes.iter().any(|e| e.file == name) {
            review.blocked.push(format!(
                "Review the different pinned definition of {id} in {name} first"
            ))
        }
    }
    board_changes(
        &sheet,
        &files,
        &selected,
        &b,
        &mut review,
        &mut impact,
        &mut changes,
    )?;
    related(s, &selected, &from, &original_code, &changes, &mut impact)?;
    if review.blocked.is_empty() {
        match verify(&files, &sheet, &changes) {
            Ok(()) => impact
                .push("Pin partition, routed pads, placements and existing nets retained".into()),
            Err(e) => review.blocked.push(e),
        }
    }
    let previous = s
        .sources()
        .iter()
        .map(|(path, src)| (path.clone(), src.digest.clone()))
        .collect();
    let d = Decision {
        schema: "ailuros.substitution/1".into(),
        id,
        from,
        original_code,
        to,
        order,
        selection,
        review,
        impact,
        revision: lince_ailuros_project::session::revision_of(s.project(), s.entry(), s.sources())
            .0,
        previous,
        reviewed: ASSETS.map(str::to_owned).to_vec(),
    };
    Ok(Proposal {
        decision: d,
        changes,
    })
}
fn seal(d: &Decision) -> Result<String, String> {
    serde_json::to_vec(d)
        .map(|b| sha256_hex(&b))
        .map_err(|e| e.to_string())
}
#[derive(Clone, Default, PartialEq)]
struct Review {
    token: Option<String>,
    seen: BTreeSet<&'static str>,
    summary: String,
}
impl Review {
    fn show(&mut self, p: &Proposal) -> Result<(), String> {
        self.seen.clear();
        self.token = Some(seal(&p.decision)?);
        self.summary = p.text();
        Ok(())
    }
    fn accept(&self, p: &Proposal) -> Result<Edit, String> {
        if self.token != Some(seal(&p.decision)?) {
            return Err("Preview the selections again. The inputs changed".into());
        }
        for label in ASSETS {
            if !self.seen.contains(label) {
                return Err(format!("Review {label} first"));
            }
        }
        p.edit()
    }
}
pub(super) fn controls(w: &mut World, parent: NodeIdx, view: &Rc<Castle>) {
    let panel = group(w, parent, "Component substitution");
    caption(
        w,
        panel,
        "Enter each component record name followed by its order code. Select references, full instance paths or sheet filenames separated by commas. Preview and review each item before approval.",
    );
    let row = look::wrap_row(w, panel);
    let fields = [
        ("Approval name", 126.),
        ("Original order", 140.),
        ("Candidate order", 140.),
        ("Affected designs", 251.),
    ]
    .map(|(label, width)| studies::forms::input(w, row, label, "", width));
    // A preview and its five decisions belong to one view of one open session.
    // Reading this signal also refreshes the impact panel on a preview without a scene edit.
    type Subject = (
        lince_content::reactive::Signal<u64>, lince_ailuros_project::Generation, Fields,
    );
    let review = w.signal(None::<(Subject, Review)>);
    let row = look::wrap_row(w, panel);
    for action in [
        "Preview substitution",
        "part",
        "symbol",
        "footprint",
        "solid",
        "simulation",
        "Approve substitution",
    ] {
        let label = if ASSETS.contains(&action) {
            format!("Review {action}")
        } else {
            action.to_owned()
        };
        let v = view.clone();
        look::button(w, row, &label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let entries = fields.map(|f| studies::forms::text(w, f).trim().to_string());
            let subject = (shared.turn, shared.session.borrow().generation(), entries.clone());
            let mut book = w.get(review)
                .filter(|(origin, _)| origin == &subject)
                .map(|(_, book)| book)
                .unwrap_or_default();
            let p = match proposal(&shared.session.borrow(), entries) {
                Ok(p) => p,
                Err(e) => return v.say(w, e),
            };
            let result = (|| -> Result<(), String> {
                if action == "Preview substitution" {
                    book.show(&p)?;
                    w.set(review, Some((subject, book)));
                    v.say(w, p.text());
                } else if action == "Approve substitution" {
                    let edit = book.accept(&p)?;
                    apply_edit(w, &v, &shared, action, edit);
                    w.set(review, None);
                } else {
                    if book.token != Some(seal(&p.decision)?) {
                        return Err("Preview the current substitution first".into());
                    }
                    let i = ASSETS
                        .iter()
                        .position(|&n| n == action)
                        .ok_or("Unknown review item")?;
                    let text = if i == 0 {
                        p.decision.review.part.join(" · ")
                    } else {
                        p.decision.review.assets[i - 1].clone()
                    };
                    book.seen.insert(action);
                    let count = book.seen.len();
                    w.set(review, Some((subject, book)));
                    v.say(w, format!("{text} · reviewed {count} of 5"));
                }
                Ok(())
            })();
            if let Err(e) = result {
                v.say(w, e)
            }
        });
    }
    let v = view.clone();
    look::status(w, panel, "Substitution impact", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        let entries = fields.map(|f| studies::forms::text(w, f).trim().to_string());
        let s = shared.session.borrow();
        if let Some(saved) = file(&entries[0])
            .ok()
            .and_then(|p| s.bytes_of(&p))
            .and_then(|b| serde_json::from_slice::<Decision>(b).ok())
        {
            if saved.id != entries[0] || saved.schema != "ailuros.substitution/1"
                || saved.reviewed != ASSETS || !saved.review.blocked.is_empty()
                || saved.selection.is_empty()
            {
                return Arc::from("Incomplete substitution record");
            }
            return Arc::from(format!(
                "Approved {} · {} {} → {} {} · {} · {}",
                saved.id,
                saved.from.id,
                saved.original_code,
                saved.to.id,
                saved.order,
                saved.selection.join(", "),
                saved.impact.join(" | ")
            ));
        }
        let subject = (shared.turn, s.generation(), entries);
        w.with(review, |state| match state {
            Some((origin, book)) if origin == &subject => Arc::from(format!(
                "{} · reviewed {} of 5", book.summary, book.seen.len()
            )),
            _ => Arc::from("Preview the current substitution first"),
        })
    });
}

#[cfg(test)]
mod tests {
    use super::ratings::tests::{divider, record};
    use super::*;
    use lince_ecad::kicad::sheet::SheetFile;
    #[test]
    fn an_approved_order_rechecks_the_supply_on_the_selected_instance() {
        use super::super::super::{erc, sheet};
        use lince_ecad::catalogue::component::{self, Bound, Rating};
        let mut s = divider();
        let mut candidate = record(&mut s, "stock", "R_Test");
        candidate.id = "limited".into();
        candidate.ratings.push(Rating {
            variant: Some("A1".into()),
            quantity: "supply voltage".into(),
            bound: Bound::Maximum,
            value: 3350.,
            unit: "mV".into(),
            tolerance: Some(50.),
            conditions: "25 C".into(),
            source: "table 9".into(),
        });
        candidate.check().unwrap();
        let p = s.preview(&Edit::Source {
            path: component::path(&candidate.id).unwrap(),
            bytes: serde_json::to_vec_pretty(&candidate).unwrap(),
        }).unwrap();
        s.apply(p).unwrap();
        let mut ids = Identities::seeded("rated divider supply");
        let rail = sheet::label(&s, "R1.1", "+5V", &mut ids).unwrap();
        let p = s.preview(&Edit::Sheet(rail)).unwrap();
        s.apply(p).unwrap();
        let voltage = |s: &Session| erc::check_sheet(s).unwrap().into_iter()
            .filter(|f| f.rule == "voltage domains").collect::<Vec<_>>();
        assert!(voltage(&s).is_empty());
        let plan = proposal(&s, ["swap", "stock A1", "limited A1", "R1"].map(str::to_owned)).unwrap();
        let mut review = Review::default();
        review.show(&plan).unwrap();
        review.seen.extend(ASSETS);
        let p = s.preview(&review.accept(&plan).unwrap()).unwrap();
        s.apply(p).unwrap();
        let found = voltage(&s);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].pins, ["R1.1"]);
        assert!(found[0].why.contains("3.3 V") && found[0].why.contains("5 V"));
        assert!(found[0].why.contains("limited A1 · 25 C · table 9"));
        s.undo().unwrap();
        assert!(voltage(&s).is_empty());
        s.redo().unwrap();
        assert_eq!(voltage(&s), found);
    }

    #[test]
    fn approve_one_order_and_preserve_the_built_design() {
        let mut s = divider();
        let before = s
            .bytes_of("electronics/divider.kicad_sch")
            .unwrap()
            .to_vec();
        let r = record(&mut s, "stock", "R_Test");
        record(&mut s, "new", "R_Test");
        let measurements = "experiments/opaque.dat";
        let report = "evidence/reading.dat";
        s.stage_derived(
            measurements,
            vec![255],
            vec!["electronics/divider.kicad_sch".into()],
            "probe 2".into(),
        )
        .unwrap();
        s.stage_derived(
            report,
            vec![253],
            vec![measurements.into()],
            "report 1".into(),
        )
        .unwrap();
        let q = |scope: &str| ["review", "stock A1", "new A1", scope].map(str::to_string);
        let one = proposal(&s, q("R1")).unwrap();
        assert!(
            one.decision.review.blocked.is_empty(),
            "{:?}",
            one.decision.review.blocked
        );
        assert_eq!(one.decision.selection.len(), 1);
        assert!(
            one.decision
                .impact
                .iter()
                .any(|line| line.contains(report) && line.contains("dependent result"))
        );
        let all = proposal(&s, q("divider.kicad_sch")).unwrap();
        assert_eq!(all.decision.selection.len(), 2);
        let mut review = Review::default();
        review.show(&one).unwrap();
        assert!(review.accept(&one).is_err());
        review.seen.extend(ASSETS);
        assert!(review.accept(&all).is_err());
        let p = s.preview(&review.accept(&one).unwrap()).unwrap();
        s.apply(p).unwrap();
        let after = s.bytes_of("electronics/divider.kicad_sch").unwrap();
        let doc = SheetFile::parse("divider.kicad_sch", after).unwrap();
        let properties = |name| &doc.symbol_by_reference(name).unwrap().properties;
        assert!(
            properties("R1")
                .iter()
                .any(|p| p.key == "Ailuros Record" && p.value == "new")
        );
        assert!(properties("R2").iter().all(|p| p.key != "Ailuros Record"));
        assert_eq!(ratings::read(&s, "stock").unwrap(), r);
        let scan = lince_ailuros_project::dependencies::discovery::Catalog::scan(&s);
        let chosen = scan
            .candidates
            .values()
            .find(|c| c.item.kind == "component-order" && c.label.contains("maker A1"))
            .unwrap();
        assert_eq!(chosen.requires.len(), 2);
        assert!(
            chosen
                .requires
                .iter()
                .all(|id| scan.candidates[id].item.kind == "component-asset")
        );
        assert!(
            scan.candidates
                .values()
                .any(|c| c.item.kind == "physical-part" && c.requires.contains(&chosen.item.id))
        );
        let copy = s.recipient_copy();
        let symbol = &r
            .asset(lince_ecad::catalogue::ArtifactKind::Symbol)
            .unwrap()
            .path;
        assert!(!copy.members.contains_key(symbol));
        assert!(!copy.members.contains_key("electronics/divider.kicad_sch"));
        assert!(s.bytes_of(symbol).is_some());
        assert!(s.require_current(report).is_err());
        let orders = Orders::read(&s).unwrap();
        let board = BoardFile::parse(
            "divider.kicad_pcb",
            s.bytes_of("electronics/divider.kicad_pcb").unwrap(),
        )
        .unwrap();
        let parts = board
            .placements()
            .iter()
            .map(|p| (p.reference().unwrap(), orders.board(p).unwrap()))
            .collect::<BTreeMap<_, _>>();
        assert!(parts["R1"].contains("maker A1"));
        assert!(parts["R1"].contains("new"));
        assert!(orders.bench("R1").unwrap().contains("maker A1"));
        assert!(!parts["R2"].contains("maker A1"));
        assert!(
            orders
                .inputs
                .contains("electronics/components/new.component.json")
        );
        let saved: Decision =
            serde_json::from_slice(s.bytes_of(&file("review").unwrap()).unwrap()).unwrap();
        assert_eq!(
            saved.previous["electronics/divider.kicad_sch"],
            sha256_hex(&before)
        );
        assert_eq!(saved.from, r);
        s.undo().unwrap();
        assert_eq!(before, s.bytes_of("electronics/divider.kicad_sch").unwrap());
        assert!(s.require_current(report).is_ok());
        assert_eq!(Orders::read(&s).unwrap().bench("R1").unwrap(), "R1");
        let mut low = r.clone();
        low.ratings[0].value = 100.;
        let findings = Assessment::compare(&r, "A1", &low, "A1", 2).unwrap();
        assert!(findings.blocked.iter().any(|x| x.contains("power")));
    }
}
