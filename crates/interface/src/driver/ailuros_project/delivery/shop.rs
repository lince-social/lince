//! Resolve the builder's variant from real occurrences before quoting.
//! Reopening always re-reads the design. Stock numbers here are estimates,
//! kept apart from confirmed material movements.
pub(super) mod process;
mod work;
use super::*;
use crate::driver::ailuros_project::{
    Shared, apply_edit,
    assembly::{handoff, model},
    circuit,
    library::Orders,
    placements,
    studies::{Inputs, Key, forms},
};
use lince_ailuros::firmware as fw;
use lince_ailuros_project::{
    bench,
    release::kit::{Bill, Extra, Offer, Origin, Position, Variant},
    removals, scene,
    session::{Edit, sha256_hex},
};
use serde::{Deserialize, Serialize};
pub(in crate::driver::ailuros_project) use work::check_cut;

pub(super) fn fitted(file: &BoardFile, p: &lince_ecad::kicad::board::Placement) -> bool {
    let Some(entry) = file.source().node(p.node) else {
        return false;
    };
    !entry.child("attr").is_some_and(|attr| {
        (1..attr.items().len()).any(|i| matches!(attr.text(i), Some("dnp" | "exclude_from_bom")))
    }) && !["dnp", "exclude_from_bom"].iter().any(|name| {
        entry
            .child(name)
            .is_some_and(|v| matches!(v.text(1), None | Some("yes" | "true" | "1")))
    })
}
struct Source {
    read: Inputs,
    positions: Vec<Position>,
}
impl Source {
    fn add(&mut self, id: String, label: String, part: String, class: &str, fitted: bool) {
        self.positions.push(Position {
            id,
            label,
            part,
            class: class.into(),
            fitted,
            population: None,
        })
    }

    fn repeat(
        &mut self,
        start: usize,
        leaves: &[occurrences::Leaf],
        design: &str,
    ) -> Result<(), String> {
        let copies = occurrences::copies(leaves, design);
        if copies[0].is_empty() {
            return Ok(());
        }
        let layout = self.positions.split_off(start);
        if layout
            .len()
            .saturating_mul(copies.len())
            .saturating_add(start)
            > 100_000
        {
            return Err("This assembly exceeds 100,000 manufacturing positions.".into());
        }
        for path in copies {
            let tag = path
                .iter()
                .skip(1)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("/");
            for template in &layout {
                let mut p = template.clone();
                if p.class == "component" {
                    p.population = Some(template.id.clone());
                }
                p.id = format!("slot/{tag}/{}", p.id);
                p.label = format!("{} · occurrence {tag}", p.label);
                self.positions.push(p)
            }
        }
        Ok(())
    }

    fn board(&mut self, s: &Session, path: &str, orders: &Orders) -> Result<(), String> {
        self.read.add(s, path)?;
        let name = path
            .strip_prefix(ELECTRONICS)
            .ok_or("Choose a project board.")?;
        let file = BoardFile::parse(name, s.bytes_of(path).ok_or("Board missing.")?)
            .map_err(|e| e.to_string())?;
        self.add(
            format!("substrate/{path}"),
            name.into(),
            path.into(),
            "bare board",
            true,
        );
        for p in file.placements() {
            let reference = p.reference().filter(|v| !v.is_empty());
            let populated = reference.is_some() && fitted(&file, p);
            let part = if populated {
                orders.board(p)?
            } else {
                p.lib_id.clone()
            };
            self.add(
                format!("{path}/{}", p.uuid),
                format!("{} · {name}", reference.unwrap_or("no reference")),
                part,
                "component",
                populated,
            )
        }
        Ok(())
    }
    fn assembly(
        &mut self,
        s: &Session,
        kind: DeliveryKind,
        entries: &[occurrences::Leaf],
    ) -> Result<(), String> {
        let doc = s.scene();
        if s.bytes_of(scene::PATH).is_some() {
            self.read.add(s, scene::PATH)?;
        }
        let assembly = model::assembly(doc)?;
        if entries.is_empty() {
            for part in s.sources().keys().filter(|p| is_part(p)) {
                self.read.add(s, part)?;
                self.add(
                    format!("part/{part}"),
                    part.clone(),
                    part.clone(),
                    "part",
                    true,
                )
            }
        }
        let boards: BTreeSet<String> = self
            .positions
            .iter()
            .filter(|p| p.class == "bare board")
            .map(|p| p.part.clone())
            .collect();
        let protoboard = self.positions.iter().any(|p| p.class == "prototype");
        for entry in entries {
            let design = &entry.design;
            if boards.contains(design) || (design == model::BENCH && protoboard) {
                continue;
            }
            if s.bytes_of(design).is_some() {
                self.read.add(s, design)?;
            }
            let tag = entry.tag();
            self.add(
                format!("slot/{tag}"),
                format!("Occurrence {tag} · {design}"),
                design.clone(),
                "part",
                true,
            );
        }

        // Electrical harnesses are placements of their own, not child
        // slots of the assembly. Join a matching routed cut just once.
        if s.bytes_of(handoff::PATH).is_some() {
            self.read.add(s, handoff::PATH)?;
        }
        let mut cables = handoff::cables(s)?;
        for (slot, p) in &doc.placements {
            let Some(h) = &p.harness else { continue };
            let label = placements::name_of(doc, *slot);
            let design = doc
                .definitions
                .get(&p.definition)
                .ok_or("Resolve the harness design.")?
                .name
                .as_ref();
            let name = p.key.as_deref().unwrap_or(design);
            let dimensions = if let Some((length, diameter)) = cables.remove(name) {
                if (length - 1000.0 * h.length.to_f64()).abs() > 1e-6 {
                    return Err(format!(
                        "Reconcile the {name} route ({length} mm) with the harness length ({} m).",
                        h.length
                    ));
                }
                format!(" · diameter {diameter} mm")
            } else {
                String::new()
            };
            let size = format!(
                "{} m · {} ways{}{dimensions}",
                h.length,
                h.ends.len(),
                if h.shield { " shielded" } else { "" }
            );
            self.add(
                format!("harness/{slot}"),
                label.clone(),
                format!("{design} · {size}"),
                "cable",
                true,
            );
            for (i, ends) in h.ends.iter().enumerate() {
                for (j, end) in ends.iter().enumerate() {
                    self.add(
                        format!("termination/{slot}/{i}/{j}"),
                        format!("{label} · {} cavity {}", end.port, end.cavity),
                        format!("terminal · {}", end.port),
                        "terminal",
                        true,
                    );
                }
            }
        }
        for (name, (length, diameter)) in cables {
            self.add(
                format!("route/{name}"),
                format!("Routed harness {name}"),
                format!("cable · {length} mm · diameter {diameter} mm"),
                "cable",
                true,
            );
        }
        if let Some(root) = assembly
            && s.bytes_of(removals::PATH).is_some()
        {
            self.read.add(s, removals::PATH)?;
            let removal = removals::Removals::read_or_empty(s.bytes_of(removals::PATH))
                .map_err(|e| e.to_string())?;
            let mut fasteners = BTreeMap::new();
            for r in removal.removals.into_iter().filter(|r| r.placement == root) {
                let Some(release) = r.release else { continue };
                let path = r
                    .moving
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("/");
                for f in release.fasteners {
                    let key = format!("fastener/{root}/{path}/{}", f.name);
                    if let Some(kind) = fasteners.insert(key.clone(), f.kind.clone()) {
                        if kind != f.kind {
                            return Err(format!("Conflicting fasteners at {key}."));
                        }
                        continue;
                    }
                    self.add(
                        key,
                        format!("{} · {}", r.name, f.name),
                        f.kind,
                        "fastener",
                        true,
                    )
                }
            }
        }
        if kind == DeliveryKind::ProgrammedUnit {
            self.read.add(s, fw::PATH)?;
            let controllers = fw::Controllers::read(s.bytes_of(fw::PATH))?;
            if controllers.all().is_empty() {
                return Err("Select a firmware project first.".into());
            }
            for c in controllers.all() {
                for path in s.sources().keys().filter(|p| {
                    p.starts_with(&c.path("")) && !p.starts_with(&c.path(fw::record::BUILD))
                }) {
                    self.read.add(s, path)?;
                }
                self.add(
                    format!("program/{}", c.folder),
                    c.placement.clone(),
                    format!("firmware/{}", c.folder),
                    "programming",
                    true,
                );
            }
        }
        Ok(())
    }
    fn read(s: &Session, v: &Variant) -> Result<Self, String> {
        let selected = v
            .board
            .as_ref()
            .map(|p| ObjectKey::Source { path: p.clone() });
        let (kind, board) = target(s, &v.target, selected.as_ref())?;
        if v.target != kind.id() || board != v.board {
            return Err("Choose this variant's target again.".into());
        }
        let mut out = Self {
            positions: vec![],
            read: Inputs::default(),
        };
        let orders = if matches!(
            kind,
            DeliveryKind::Board | DeliveryKind::Kit | DeliveryKind::ProgrammedUnit
        ) {
            let orders = Orders::read(s)?;
            for path in &orders.inputs {
                out.read.add(s, path)?;
            }
            orders
        } else {
            Orders::default()
        };
        let leaves = if kind == DeliveryKind::Board {
            vec![]
        } else {
            occurrences::leaves(s.scene())?
        };
        match kind {
            DeliveryKind::Board => {
                out.board(s, board.as_deref().ok_or("Choose a board.")?, &orders)?
            }
            DeliveryKind::Mount | DeliveryKind::Drawing => out.assembly(s, kind, &leaves)?,
            DeliveryKind::Kit | DeliveryKind::ProgrammedUnit => {
                let list = boards(s);
                let bench_used = leaves.iter().any(|l| l.design == model::BENCH);
                if (list.is_empty() || bench_used)
                    && let Some((layout, contacts)) = circuit::bench(s)?
                {
                    let start = out.positions.len();
                    for path in [bench::LAYOUT_PATH, bench::CONTACTS_PATH] {
                        out.read.add(s, path)?
                    }
                    out.add(
                        "prototype".into(),
                        layout.board.clone(),
                        layout.board.clone(),
                        "prototype",
                        true,
                    );
                    let jumpers = layout.jumper_parts();
                    for part in contacts
                        .rows()
                        .iter()
                        .map(|row| row.part.as_str())
                        .collect::<BTreeSet<_>>()
                    {
                        let wire = jumpers.contains(part);
                        out.add(
                            format!("bench/{part}"),
                            part.into(),
                            if wire {
                                "jumper".into()
                            } else {
                                orders.bench(part)?
                            },
                            if wire { "cable" } else { "component" },
                            true,
                        )
                    }
                    out.repeat(start, &leaves, model::BENCH)?;
                }
                for path in list {
                    let start = out.positions.len();
                    out.board(s, &path, &orders)?;
                    out.repeat(start, &leaves, &path)?;
                }
                out.assembly(s, kind, &leaves)?;
            }
        }
        out.positions.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }
}
struct Job {
    key: Key,
    v: Variant,
    bill: Bill,
    read: Inputs,
}
impl Job {
    fn read(s: &Session, id: &str) -> Result<Self, String> {
        let key = Key::new("kit", id)?;
        let v = key.read::<Variant>(s)?;
        let mut source = Source::read(s, &v)?;
        source.read.add(s, &key.path())?;
        let bill = v.expand(&source.positions)?;
        Ok(Self {
            key,
            v,
            bill,
            read: source.read,
        })
    }
    fn part(&self, typed: &str) -> Result<String, String> {
        if let Some(index) = typed.strip_prefix('#') {
            let i = index
                .parse::<usize>()
                .map_err(|_| "Use # followed by a line number.")?;
            return i
                .checked_sub(1)
                .and_then(|n| self.bill.lines.keys().nth(n))
                .cloned()
                .ok_or("Choose a part line.".into());
        }
        self.bill
            .lines
            .contains_key(typed)
            .then(|| typed.to_owned())
            .ok_or("Enter #line or copy the part identity.".into())
    }
    fn edit(&self, s: &Session) -> Result<Edit, String> {
        self.v.expand(&Source::read(s, &self.v)?.positions)?;
        self.key.edit(&self.v)
    }
    fn option(&self, part: &str, name: &str) -> Result<&Offer, String> {
        if !self.bill.lines.contains_key(part) {
            return Err(format!("{part} is no longer fitted in this variant."));
        }
        self.v
            .choices
            .get(part)
            .and_then(|c| c.offers.get(name))
            .ok_or_else(|| "Record this process option first.".into())
    }
}
fn option([origin, process, sku, data, approval]: [String; 5]) -> Result<Offer, String> {
    let d = data.split_whitespace().collect::<Vec<_>>();
    let [cents, stock, yield_bp, days] = d.as_slice() else {
        return Err("Enter cents per input, stock, yield basis points and lead days.".into());
    };
    Ok(Offer {
        origin: Origin::parse(&origin)?,
        process,
        sku,
        approval,
        cents: cents.parse().map_err(|_| "Price in whole cents.")?,
        stock: stock.parse().map_err(|_| "Whole stock units.")?,
        yield_bp: yield_bp.parse().map_err(|_| "Use basis points of yield.")?,
        lead_days: days.parse().map_err(|_| "Lead time in whole days.")?,
    })
}

#[derive(Clone, Copy)]
struct Form {
    id: NodeIdx,
    part: NodeIdx,
    name: NodeIdx,
}
fn text(w: &World, id: NodeIdx) -> String {
    look::field_text(w, id).trim().to_owned()
}
impl Form {
    fn job(&self, w: &World, s: &Session) -> Result<Job, String> {
        Job::read(s, &text(w, self.id))
    }
    fn review(&self, w: &World, s: &Session) -> Result<(Job, String, String), String> {
        let job = self.job(w, s)?;
        let part = job.part(&text(w, self.part))?;
        let name = text(w, self.name);
        crate::driver::ailuros_project::studies::name(&name)?;
        Ok((job, part, name))
    }
}
fn action(
    w: &mut World,
    row: NodeIdx,
    view: &Rc<Castle>,
    title: &'static str,
    act: impl Fn(&World, &Shared, &Session) -> Result<Edit, String> + 'static,
) {
    let view = view.clone();
    look::button(w, row, title, move |w| {
        let Some(shared) = view.shared(w) else {
            return view.say(w, "Open a project first.");
        };
        let edit = act(w, &shared, &shared.session.borrow());
        match edit {
            Ok(edit) => apply_edit(w, &view, &shared, title, edit),
            Err(e) => view.say(w, e),
        }
    });
}
pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let group = group(w, body, "Kit planning");
    caption(
        w,
        group,
        "Choose kit, mount, board or programmed-unit. For board, select the layout. Give each variant its own name. The kit list follows the actual occurrences, including unpopulated positions.",
    );
    let row = look::wrap_row(w, group);
    let id = forms::input(w, row, "Build variant", "standard", 120.);
    let kit = forms::input(w, row, "Configuration", "kit", 130.);
    let copies = forms::input(w, row, "Sets", "1", 70.);
    action(w, row, view, "Save build variant", move |w, shared, s| {
        let key = Key::new("kit", &text(w, id))?;
        let (kind, board) = target(s, &text(w, kit), shared.selected().as_ref().map(|o| &o.key))?;
        let n = text(w, copies)
            .parse()
            .map_err(|_| "Enter the whole number of sets.")?;
        let mut v = Variant::new(kind.id(), board, n);
        if s.bytes_of(&key.path()).is_some() {
            let old = key.read::<Variant>(s)?;
            if v.target != old.target || v.board != old.board {
                return Err("Use a different variant name for a different target.".into());
            }
            v = Variant { copies: n, ..old };
        }
        v.expand(&Source::read(s, &v)?.positions)?;
        key.edit(&v)
    });
    let position = forms::input(w, row, "Position ID", "", 195.);
    for (name, skip) in [("Omit position", true), ("Restore position", false)] {
        action(w, row, view, name, move |w, _, s| {
            let k = Key::new("kit", &text(w, id))?;
            let mut v = k.read::<Variant>(s)?;
            let pos = text(w, position);
            let source = Source::read(s, &v)?;
            let pattern = source
                .positions
                .iter()
                .find(|p| (p.id == pos || p.choice() == pos) && p.fitted && p.class == "component")
                .map(|p| p.choice().to_owned());
            if skip {
                let choice = pattern.ok_or("Choose a fitted component by its position ID. Repeated layouts share their population.")?;
                v.omit.insert(choice);
            } else if !v.omit.remove(pattern.as_ref().unwrap_or(&pos)) {
                return Err("Choose an omission made in this variant. Restore a board-level omission on the board.".into());
            }
            k.edit(&v)
        });
    }
    let row = look::wrap_row(w, group);
    let part = forms::input(w, row, "Part line or #number", "", 180.);
    let name = forms::input(w, row, "Option name", "", 120.);
    let form = Form { id, part, name };
    let filter = forms::input(w, row, "Show one line or all", "all", 125.);
    let vc = view.clone();
    look::status(w, group, "Kit bill and alternatives", move |w| {
        let Some(shared) = vc.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        let id = forms::text(w, id);
        let filter = forms::text(w, filter);
        let session = shared.session.borrow();
        Arc::from(
            Job::read(&session, id.trim())
                .and_then(|j| {
                    let wanted = match filter.trim() {
                        "" | "all" => None,
                        one => Some(j.part(one)?),
                    };
                    j.bill.compare(&j.v, wanted.as_deref(), |part| {
                        process::selected(&session, &j, part).map(|s| (s.name, s.offer))
                    })
                })
                .unwrap_or_else(|e| e),
        )
    });
    crate::driver::ailuros_project::openness::inventory_controls(w, group, view);
    caption(
        w,
        group,
        "For each fitted occurrence of the part line, include a named spare or consumable. State a unit, such as a 1 g dose, in the supply name. Reuse a part identity for identical stock.",
    );
    let row = look::wrap_row(w, group);
    let extra = forms::input(w, row, "Allowance name", "", 130.);
    let supply = forms::input(w, row, "Supply and unit", "", 165.);
    let per = forms::input(w, row, "Per occurrence", "1", 95.);
    for (title, spare) in [("Include spare", true), ("Include consumable", false)] {
        action(w, row, view, title, move |w, _, s| {
            let mut job = form.job(w, s)?;
            let anchor = job.part(&text(w, part))?;
            let per = text(w, per)
                .parse()
                .map_err(|_| "Use whole units of supply.")?;
            job.v.extras.insert(
                text(w, extra),
                Extra {
                    anchor,
                    supply: text(w, supply),
                    per,
                    spare,
                },
            );
            job.edit(s)
        });
    }
    action(w, row, view, "Remove allowance", move |w, _, s| {
        let k = Key::new("kit", &text(w, id))?;
        let mut v = k.read::<Variant>(s)?;
        v.extras
            .remove(&text(w, extra))
            .ok_or("Enter a saved allowance name.")?;
        k.edit(&v)
    });
    caption(
        w,
        group,
        "Record alternate processes under distinct option names. Use purchased, fabricated, recovered or programmed. Give cents per input, available stock, yield in basis points and lead days. 10000 means full yield.",
    );
    let row = look::wrap_row(w, group);
    let fields = [
        ("Supply type", "purchased", 110.),
        ("Supply process", "", 140.),
        ("Order identity", "", 130.),
        ("Cents stock yield days", "", 170.),
        ("Approval reference", "", 150.),
    ]
    .map(|(a, b, c)| forms::input(w, row, a, b, c));
    action(w, row, view, "Record alternative", move |w, _, s| {
        let (mut job, part, name) = form.review(w, s)?;
        let offer = option(fields.map(|id| text(w, id)))?;
        let opts = job.v.choices.entry(part).or_default();
        if opts.chosen.as_ref() == Some(&name) {
            opts.chosen = None;
            opts.decision = None;
        }
        opts.offers.insert(name, offer);
        job.edit(s)
    });
    let v = view.clone();
    look::button(w, row, "Load alternative", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let offer = form
            .review(w, &shared.session.borrow())
            .and_then(|(j, p, n)| j.option(&p, &n).cloned());
        match offer {
            Err(e) => v.say(w, e),
            Ok(o) => {
                for (field, value) in fields.into_iter().zip([
                    o.origin.name().to_owned(),
                    o.process,
                    o.sku,
                    format!("{} {} {} {}", o.cents, o.stock, o.yield_bp, o.lead_days),
                    o.approval,
                ]) {
                    w.set_field_text(field, &value);
                }
            }
        }
    });
    process::controls(w, group, view, form);
    work::controls(w, group, view, form);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workshop_candidate_keeps_denominator_and_origin() {
        let item = option(["recovered", "clean", "A", "100 2 7500 4", "sheet"].map(str::to_owned))
            .unwrap();
        assert_eq!(item.origin, Origin::Recovered);
        let cost = item.estimate(3).unwrap();
        assert_eq!((cost.shortage, cost.cost), (2, 400));
        assert!(option(["assembled", "x", "y", "1 2 3 4", ""].map(str::to_owned)).is_err());
    }
}
