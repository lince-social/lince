//! Reservations are project-local intents. A confirmed cut already owns
//! the material movement, waste and recovered offcut. Refer to that cut
//! by identity here so previewing and proposing cannot post it again.
use super::*;
use crate::operations::drafts::shortages::{Contribution, Unit, Work};
use lince_ailuros_project::stock;

fn id(v: impl Serialize) -> Result<String, String> {
    serde_json::to_vec(&v)
        .map(|v| sha256_hex(&v))
        .map_err(|e| e.to_string())
}
fn key(job: &Job, part: &str) -> Result<Key, String> {
    Key::new("work", &id((&job.key.id, part))?)
}
fn amount(s: &str) -> Result<u64, String> {
    s.parse::<u64>()
        .map_err(|_| "Enter whole pieces or labor minutes.".into())
}
fn unit(s: &str) -> Result<Unit, String> {
    match s {
        "stock" => Ok(Unit::Piece),
        "labor" => Ok(Unit::Minute),
        _ => Err("Choose stock or labor.".into()),
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Hold {
    variant: String,
    part: String,
    option: String,
    source: String,
    sku: String,
    location: String,
    quantity: u64,
    recovered_g: Option<u64>,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reservations {
    lots: BTreeMap<String, Hold>,
}
fn reservations() -> Result<Key, String> {
    Key::new("reservations", "lots")
}
impl Reservations {
    fn read(s: &Session) -> Result<Self, String> {
        let key = reservations()?;
        if s.bytes_of(&key.path()).is_none() {
            return Ok(Self::default());
        }
        let r = key.read::<Self>(s)?;
        if r.lots.len() > 100_000
            || r.lots.iter().any(|(name, h)| {
                name.trim().is_empty() || h.quantity == 0 || h.location.trim().is_empty()
            })
        {
            return Err("Review the named lots and quantities in reservations.".into());
        }
        Ok(r)
    }
    fn held(&self, sku: &str, except: Option<(&str, &str, &str)>) -> Result<u64, String> {
        self.lots
            .values()
            .filter(|h| h.sku == sku && except != Some((&h.variant, &h.part, &h.source)))
            .try_fold(0u64, |sum, h| {
                sum.checked_add(h.quantity)
                    .ok_or("Lot total overflow.".into())
            })
    }
    fn add(&mut self, lot: String, h: Hold, stock: u64, gross: u64) -> Result<(), String> {
        if lot.trim().is_empty()
            || h.location.trim().is_empty()
            || h.quantity == 0
            || self.lots.contains_key(&lot)
        {
            return Err("Name a new lot, its location and a positive quantity. A held lot cannot be promised twice.".into());
        }
        let total = self.held(&h.sku, None)?;
        if total.checked_add(h.quantity).is_none_or(|n| n > stock) {
            return Err(
                "Already reserved plus requested units exceed available input stock.".into(),
            );
        }
        let other = self.held(&h.sku, Some((&h.variant, &h.part, &h.source)))?;
        if total - other + h.quantity > gross {
            return Err("This line would reserve more than its gross requirement.".into());
        }
        self.lots.insert(lot, h);
        Ok(())
    }
}
/// Confirming material movement must respect outstanding workshop holds.
/// Unreserved cuts still go through the ordinary material ledger.
pub(in crate::driver::ailuros_project) fn check_cut(
    s: &Session,
    cut: &stock::Cut,
) -> Result<(), String> {
    let holds = Reservations::read(s)?;
    if let Some(name) = std::iter::once(&cut.product)
        .chain(cut.offcut.iter())
        .find(|name| holds.lots.contains_key(*name))
    {
        return Err(format!(
            "Lot {name} is reserved. Give the product and offcut unused identities."
        ));
    }
    let Some(h) = holds.lots.get(&cut.input) else {
        return Ok(());
    };
    let part = cut.region.split('#').next().unwrap_or_default();
    if part != h.part {
        return Err(format!(
            "{} is held for {} in {}. Release the reservation before reassigning it.",
            cut.input, h.part, h.variant
        ));
    }
    let j = Job::read(s, &h.variant)?;
    let current = process::selected(s, &j, part)?;
    let stamp = id((&current.inputs, part, current.name))?;
    if stamp != h.source
        || current.name != h.option
        || current.offer.sku != h.sku
        || h.recovered_g.is_some_and(|grams| grams != cut.issued_g)
    {
        return Err(
            "The held part, process or recovered lot changed. Reconcile the reservation first."
                .into(),
        );
    }
    Ok(())
}

fn derive(s: &Session, j: &Job, part: &str, available: u64) -> Result<Work, String> {
    let selected = process::selected(s, j, part)?;
    let estimate = selected.offer.estimate(j.bill.lines[part].count)?;
    let stamp = id((&selected.inputs, part, selected.name))?;
    let sku = &selected.offer.sku;
    let elsewhere = Reservations::read(s)?.held(sku, Some((&j.key.id, part, &stamp)))?;
    let stock = u64::from(selected.offer.stock).saturating_sub(elsewhere);
    Ok(Work::takeoff(
        stamp,
        sku.clone(),
        (estimate.gross, stock),
        selected.offer.process.clone(),
        (selected.minutes, available),
    ))
}
fn saved(s: &Session, j: &Job, part: &str) -> Result<Work, String> {
    let w = key(j, part)?.read::<Work>(s)?;
    let labor = w.needs.get(&Unit::Minute).ok_or("Missing labor takeoff.")?;
    if !w.same_takeoff(&derive(s, j, part, labor.available)?) {
        return Err("This work plan is stale. Reconcile the chosen process, stock, labor and previous proposals.".into());
    }
    Ok(w)
}

fn impacted(s: &Session, read: &Inputs) -> Vec<String> {
    let mut reach = read.paths().into_iter().collect::<BTreeSet<_>>();
    let mut pending = Vec::<String>::new();
    let mut reverse = BTreeMap::<&str, Vec<&str>>::new();
    for (path, item) in s.sources() {
        for input in &item.inputs {
            reverse.entry(input).or_default().push(path)
        }
        if reach.contains(path) {
            pending.push(path.clone())
        }
    }
    while let Some(path) = pending.pop() {
        if let Some(next) = reverse.get(path.as_str()) {
            for &n in next {
                if reach.insert(n.into()) {
                    pending.push(n.into())
                }
            }
        }
    }
    reach
        .into_iter()
        .filter(|p| !read.0.contains_key(p))
        .collect()
}
#[derive(Serialize)]
struct Preview {
    lot: String,
    hold: Hold,
    current: bool,
    affected: Vec<String>,
    read: Inputs,
    digest: String,
    inventory: String,
    description: String,
}
fn preview(
    s: &Session,
    j: &Job,
    part: &str,
    name: &str,
    [lot, location, n]: [String; 3],
) -> Result<Preview, String> {
    let offer = j.option(part, name)?;
    process::eligible(s, j, part, name)?;
    let option = process::selected(s, j, part).ok();
    let old = option.as_ref().map_or("unselected", |o| o.name);
    let current = old == name;
    let mut read = j.read.clone();
    if let Some(o) = option {
        read.include(&o.inputs)?
    }
    let stamp = id((&read, part, name))?;
    let cuts = stock::Record::read(s.bytes_of(stock::PATH)).map_err(|e| e.to_string())?;
    let recovered = cuts.cuts.iter().find(|c| c.offcut.as_deref() == Some(&lot));
    if cuts.cuts.iter().any(|c| c.input == lot || c.product == lot) {
        return Err("This lot already has a confirmed material movement.".into());
    }
    let quantity = amount(&n)?;
    if let Some(cut) = recovered {
        if offer.origin != Origin::Recovered || quantity != 1 {
            return Err("Use one intact recovered lot for an existing offcut.".into());
        }
        let assignment = lince_specimen::properties::library::Library::read_or_empty(
            s.bytes_of(lince_specimen::properties::library::PATH),
        )?;
        if assignment.assigned(part) != Some(&cut.material) {
            return Err(
                "This recovered stock and the selected part have different material revisions."
                    .into(),
            );
        }
    }
    let hold = Hold {
        variant: j.key.id.clone(),
        part: part.into(),
        option: name.into(),
        source: stamp,
        sku: offer.sku.clone(),
        quantity,
        location,
        recovered_g: recovered.map(|c| c.offcut_g),
    };
    let mut holds = Reservations::read(s)?;
    let digest = id(&holds)?;
    let inventory = id(&cuts)?;
    let line = &j.bill.lines[part];
    holds.add(
        lot.clone(),
        hold.clone(),
        offer.stock.into(),
        offer.estimate(line.count)?.gross,
    )?;
    let affected = impacted(s, &read);
    let labels = line
        .uses
        .iter()
        .map(|u| u.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let description = format!(
        "{} · {part} · {old} → {name} · {} × {} from {lot} at {} · offcut {:?} g\nApplies to {labels}\nA design substitution requires new fit, material, power, calibration, inspection, work and release decisions. Recheck these derived files · {}\n{}",
        j.key.id,
        quantity,
        offer.sku,
        hold.location,
        hold.recovered_g,
        affected.join(", "),
        if current {
            "This preview can reserve a project lot. Confirm actual cuts separately under Materials."
        } else {
            "Choose this process and preview again before reserving."
        }
    );
    Ok(Preview {
        lot,
        hold,
        current,
        read,
        digest,
        inventory,
        affected,
        description,
    })
}

fn lots(s: &Session) -> Result<String, String> {
    let holds = Reservations::read(s)?;
    let stock = stock::Record::read(s.bytes_of(stock::PATH)).map_err(|e| e.to_string())?;
    let mut rows = vec![];
    for (lot, h) in holds.lots {
        let state = if let Some(cut) = stock.cuts.iter().find(|c| c.input == lot) {
            format!(
                "confirmed material transfer to {} · see cut at {} s",
                cut.product, cut.at_s
            )
        } else if Job::read(s, &h.variant)
            .and_then(|j| derive(s, &j, &h.part, 0))
            .is_ok_and(|current| current.source == h.source)
        {
            "reserved in project only".into()
        } else {
            "held against changed inputs · reconcile before reuse".into()
        };
        rows.push(format!(
            "{lot} at {} · {} × {} · {} · {} · {state}",
            h.location, h.quantity, h.sku, h.variant, h.part
        ));
    }
    rows.extend(crate::driver::ailuros_project::part::materials::stock::notes(s)?);
    if rows.is_empty() {
        rows.push("No reserved lots or confirmed material transfers.".into())
    }
    Ok(rows.join("\n"))
}
fn work_edit(
    w: &World,
    s: &Session,
    form: Form,
    transform: impl FnOnce(&mut Work) -> Result<(), String>,
) -> Result<Edit, String> {
    let j = form.job(w, s)?;
    let p = j.part(&text(w, form.part))?;
    let k = key(&j, &p)?;
    let mut work = k.read::<Work>(s)?;
    transform(&mut work)?;
    work.describe()?;
    k.edit(&work)
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>, form: Form) {
    let panel = group(w, body, "Workshop work and stock");
    caption(
        w,
        panel,
        "Select a part line with an approved process above. Give labor already available in minutes for this batch. Negative Needs and positive Contributions remain local proposals.",
    );
    let row = look::wrap_row(w, panel);
    let minutes = forms::input(w, row, "Available minutes", "0", 110.);
    action(w, row, v, "Derive work needs", move |w, _, s| {
        let j = form.job(w, s)?;
        let p = j.part(&text(w, form.part))?;
        let work = derive(s, &j, &p, amount(&text(w, minutes))?)?;
        let key = key(&j, &p)?;
        if s.bytes_of(&key.path()).is_some() {
            let existing = key.read::<Work>(s)?;
            if work.same_takeoff(&existing) {
                return Err("The existing Needs are current.".into());
            }
            if existing
                .needs
                .values()
                .any(|n| !n.proposals.is_empty() || n.record.is_some())
            {
                return Err("Withdraw the previous proposals and clear the previous Need links before replacing this takeoff.".into());
            }
        }
        key.edit(&work)
    });
    let resource = forms::input(w, row, "stock or labor", "stock", 95.);
    let record = forms::input(w, row, "Workspace Need reference", "", 145.);
    action(w, row, v, "Link or clear Need", move |w, _, s| {
        let unit = unit(&text(w, resource))?;
        let id = text(w, record);
        work_edit(w, s, form, |work| {
            work.link(unit, (!id.is_empty()).then_some(id))
        })
    });
    let row = look::wrap_row(w, panel);
    let proposal = forms::input(w, row, "Proposal ID", "", 105.);
    let provider = forms::input(w, row, "Contributor", "", 120.);
    let count = forms::input(w, row, "Pieces or minutes", "", 115.);
    let terms = forms::input(w, row, "Proposed terms", "", 155.);
    action(w, row, v, "Propose Contribution", move |w, _, s| {
        let j = form.job(w, s)?;
        let p = j.part(&text(w, form.part))?;
        let mut draft = saved(s, &j, &p)?;
        let offer = Contribution {
            by: text(w, provider),
            amount: amount(&text(w, count))?,
            offer: text(w, terms),
        };
        draft.propose(unit(&text(w, resource))?, text(w, proposal), offer)?;
        key(&j, &p)?.edit(&draft)
    });
    action(w, row, v, "Withdraw proposal", move |w, _, s| {
        work_edit(w, s, form, |work| {
            work.needs
                .get_mut(&unit(&text(w, resource))?)
                .and_then(|n| n.proposals.remove(&text(w, proposal)))
                .ok_or("Choose the proposal ID and stock or labor.")?;
            Ok(())
        })
    });
    let view = v.clone();
    look::status(w, panel, "Work needs and proposals", move |w| {
        let Some(shared) = view.shared(w) else {
            return Arc::from("No project.");
        };
        let _ = w.get(shared.turn);
        let [id, p] = [form.id, form.part].map(|f| forms::text(w, f));
        let s = shared.session.borrow();
        Arc::from(
            (|| -> Result<String, String> {
                let j = Job::read(&s, id.trim())?;
                let part = j.part(p.trim())?;
                let work = key(&j, &part)?.read::<Work>(&s)?;
                let status = saved(&s, &j, &part)
                    .err()
                    .unwrap_or_else(|| "Current work draft".into());
                Ok(format!("{status}\n{}", work.describe()?.join("\n")))
            })()
            .unwrap_or_else(|e| e),
        )
    });
    let row = look::wrap_row(w, panel);
    let fields = [
        ("Lot identity", 138.),
        ("Stock location", 135.),
        ("Units to hold", 94.),
    ]
    .map(|(n, d)| forms::input(w, row, n, "", d));
    let shown = w.signal(Arc::<str>::from(
        "Preview a process or substitution before reserving a lot.",
    ));
    let cache = Rc::new(RefCell::new(None::<String>));
    let stored = cache.clone();
    let view = v.clone();
    look::button(w, row, "Preview substitution and lot", move |w| {
        stored.borrow_mut().take();
        let Some(shared) = view.shared(w) else {
            return view.say(w, "Open a project first.");
        };
        let s = shared.session.borrow();
        let answer = (|| -> Result<String, String> {
            let (j, p, n) = form.review(w, &s)?;
            let plan = preview(&s, &j, &p, &n, fields.map(|id| text(w, id)))?;
            *stored.borrow_mut() = Some(id(&plan)?);
            Ok(plan.description)
        })();
        w.set(shown, answer.unwrap_or_else(|e| e).into());
    });
    action(w, row, v, "Reserve reviewed lot", move |w, _, s| {
        let (j, p, n) = form.review(w, s)?;
        let plan = preview(s, &j, &p, &n, fields.map(|id| text(w, id)))?;
        if !plan.current || cache.borrow_mut().take() != Some(id(&plan)?) {
            return Err(
                "Choose this option and preview the exact current impact and lot first.".into(),
            );
        }
        let mut book = Reservations::read(s)?;
        let offer = j.option(&p, &n)?;
        book.add(
            plan.lot,
            plan.hold,
            offer.stock.into(),
            offer.estimate(j.bill.lines[&p].count)?.gross,
        )?;
        reservations()?.edit(&book)
    });
    action(w, row, v, "Release unused reservation", move |w, _, s| {
        let mut book = Reservations::read(s)?;
        let lot = text(w, fields[0]);
        if stock::Record::read(s.bytes_of(stock::PATH))
            .map_err(|e| e.to_string())?
            .cuts
            .iter()
            .any(|c| c.input == lot)
        {
            return Err("This material movement is confirmed. Keep its lot history.".into());
        }
        let held = book.lots.get(&lot).ok_or("Choose a reserved lot.")?;
        if held.variant != text(w, form.id) {
            return Err("Open the variant holding this lot.".into());
        }
        book.lots.remove(&lot);
        reservations()?.edit(&book)
    });
    look::status(w, panel, "Substitution impact", move |w| w.get(shown));
    let view = v.clone();
    look::status(w, panel, "Lot reservations and recovery", move |w| {
        let Some(shared) = view.shared(w) else {
            return Arc::from("No project.");
        };
        let _ = w.get(shared.turn);
        Arc::from(lots(&shared.session.borrow()).unwrap_or_else(|e| e))
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reservations_do_not_allow_reusing_a_lot_or_double_allocating_stock() {
        let mut book = Reservations::default();
        let mut h = Hold {
            variant: "A".into(),
            part: "plate".into(),
            option: "first".into(),
            source: "source".into(),
            sku: "sheet".into(),
            location: "rack".into(),
            quantity: 2,
            recovered_g: None,
        };
        book.add("L".into(), h.clone(), 3, 2).unwrap();
        assert!(book.add("L".into(), h.clone(), 5, 4).is_err());
        assert!(book.add("M".into(), h.clone(), 5, 2).is_err());
        h.variant = "B".into();
        assert!(book.add("M".into(), h.clone(), 3, 4).is_err());
        h.quantity = 1;
        book.add("M".into(), h, 3, 4).unwrap();
        assert_eq!(book.held("sheet", None).unwrap(), 3);
    }
}
