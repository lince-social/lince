//! Rebuild the confirmed cut history through Geist. Every issued gram must reach
//! the product, a traceable reusable lot or waste. No forecast enters this path.
use super::*;
use lince_ailuros_project::stock::{Cut, PATH, Record};
use lince_laboratory::geist::site::stock::{
    Boundary, Change as Transfer, Component, Ledger, Location, Lot, Portion, Product,
};
use std::collections::BTreeMap;

/// Lot ids are stable in posting order. The fourth id in each group belongs to
/// waste, which can never be selected as an input.
fn ledger(record: &Record) -> Result<Ledger, String> {
    let mut lots = BTreeMap::new();
    let mut materials = BTreeMap::new();
    let mut opening = Vec::new();
    let mut transfers = Vec::new();
    for (i, cut) in record.cuts.iter().enumerate() {
        let base = 4 * i as u64 + 1;
        let component = *materials
            .entry(cut.material.identity())
            .or_insert(Component::Custom(base));
        let input = *lots.entry(cut.input.as_str()).or_insert_with(|| {
            let mut raw = Lot::single(base, &cut.input, 1, component, cut.issued_g);
            raw.uncertainty_g = cut.uncertainty_g;
            opening.push(raw);
            base
        });
        let mut outputs = Vec::new();
        for (offset, name, grams) in [
            (1, cut.product.as_str(), cut.product_g),
            (2, cut.offcut.as_deref().unwrap_or(""), cut.offcut_g),
            (3, "waste", cut.waste_g),
        ] {
            if grams == 0 {
                continue;
            }
            let mut lot = Lot::single(base + offset, name, 1, component, grams);
            lot.uncertainty_g = (u128::from(grams) * u128::from(cut.uncertainty_g))
                .div_ceil(u128::from(cut.issued_g)) as u64;
            if offset == 2 {
                lots.insert(name, lot.id);
            }
            outputs.push(Product::split(input, lot));
        }
        transfers.push((
            cut.at_s,
            Transfer {
                transaction: base,
                holder: 1,
                geometry: 1,
                until_s: cut.at_s + 1,
                inputs: vec![Portion {
                    lot: input,
                    component,
                    grams: cut.issued_g,
                }],
                outputs,
                boundary: Boundary::Internal,
            },
        ));
    }
    let shop = Location {
        name: "Project workshop".into(),
        east_north_mm: [0, 0],
        capacity_g: u64::MAX,
        custodian: 1,
    };
    let mut ledger = Ledger::new(1, 1, BTreeMap::from([(1, shop)]), opening)?;
    for (at, transfer) in transfers {
        ledger.reserve(ledger.revision(), at, transfer.clone())?;
        ledger.commit(&transfer, ledger.geometry(), at)?;
    }
    ledger.audit()?;
    Ok(ledger)
}

pub(crate) fn notes(session: &Session) -> Result<Vec<String>, String> {
    let record = Record::read(session.bytes_of(PATH)).map_err(|e| e.to_string())?;
    if record.cuts.is_empty() {
        return Ok(Vec::new());
    }
    let stock = ledger(&record)?;
    let mut lines = Vec::new();
    for (i, cut) in record.cuts.iter().enumerate() {
        let recovered = cut.offcut.as_ref().map_or_else(
            || "none".to_owned(),
            |name| {
                let state = if stock.lot(4 * i as u64 + 3).is_some() {
                    "available"
                } else {
                    "used"
                };
                format!("{name} {} g ({state})", cut.offcut_g)
            },
        );
        lines.push(format!(
            "Confirmed cut {} s · {} [{}] · {} · {} {} ± {} g → {} {} g · offcut {recovered} · waste {} g",
            cut.at_s, cut.region, &cut.part_digest[..12], cut.material.identity(),
            cut.input, cut.issued_g, cut.uncertainty_g, cut.product, cut.product_g, cut.waste_g
        ));
    }
    Ok(lines)
}

fn prepare(session: &Session, part: &str, fields: [String; 6]) -> Result<Cut, String> {
    let [scope, input, product, offcut, amounts, at] = fields;
    let region = if scope.trim().is_empty() {
        part.into()
    } else {
        format!("{part}#{}", scope.trim())
    };
    let library = Library::read_or_empty(session.bytes_of(library::PATH))?;
    let material = library
        .assigned(&region)
        .ok_or_else(|| format!("Assign {region} first"))?
        .clone();
    let grams = amounts
        .split(',')
        .map(|s| s.trim().parse::<u64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Use whole grams from zero")?;
    let [issued_g, product_g, offcut_g, waste_g, uncertainty_g] = grams.as_slice() else {
        return Err("Give issued, product, offcut, waste and uncertainty in grams".into());
    };
    let cut = Cut {
        at_s: at
            .trim()
            .parse()
            .map_err(|_| "Give the cut time in whole seconds")?,
        region,
        material,
        part_digest: session
            .sources()
            .get(part)
            .ok_or("Missing part")?
            .digest
            .clone(),
        input: input.trim().into(),
        product: product.trim().into(),
        offcut: (!offcut.trim().is_empty()).then(|| offcut.trim().to_owned()),
        issued_g: *issued_g,
        product_g: *product_g,
        offcut_g: *offcut_g,
        waste_g: *waste_g,
        uncertainty_g: *uncertainty_g,
    };
    crate::driver::ailuros_project::delivery::check_cut(session, &cut)?;
    let record = Record::with_cut(session, cut.clone()).map_err(|e| e.to_string())?;
    ledger(&record)?;
    Ok(cut)
}

pub(super) fn controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    editor: &Rc<Editor>,
    part: NodeIdx,
) {
    caption(
        w,
        section,
        "Actual stock · enter an issued lot or an available offcut. Leave scope blank for a whole part.",
    );
    caption(
        w,
        section,
        "Whole grams in order · issued, product, offcut, waste, uncertainty. Leave the offcut name blank for zero.",
    );
    let row = look::wrap_row(w, section);
    let fields = [
        "Cut scope",
        "Issued lot",
        "Product lot",
        "Offcut lot",
        "Cut grams",
        "Cut time s",
    ]
    .map(|label| {
        let col = look::column(w, row, 2.);
        caption(w, col, label);
        field(
            w,
            col,
            label,
            "",
            if label == "Cut grams" { 170. } else { 105. },
        )
    });
    let (v, ed) = (view.clone(), editor.clone());
    let held = Rc::new(RefCell::new(None::<Assignment>));
    let show = w.signal(Arc::<str>::from("No cut previewed."));
    let pending = held.clone();
    look::button(w, row, "Preview cut", move |w| {
        pending.borrow_mut().take();
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let path = target(&shared, &ed, &look::field_text(w, part));
        let values = fields.map(|f| look::field_text(w, f));
        let session = shared.session.borrow();
        let text = match path.and_then(|p| prepare(&session, &p, values)) {
            Err(why) => format!("Refused · {why}"),
            Ok(cut) => {
                let text = format!(
                    "{} · {} · {} {} ± {} g → {} {} g · offcut {} {} g · waste {} g · only confirm an actual cut",
                    cut.region,
                    cut.material.identity(),
                    cut.input,
                    cut.issued_g,
                    cut.uncertainty_g,
                    cut.product,
                    cut.product_g,
                    cut.offcut.as_deref().unwrap_or("none"),
                    cut.offcut_g,
                    cut.waste_g
                );
                *pending.borrow_mut() = Some(Assignment {
                    owner: Rc::downgrade(&shared.session),
                    generation: session.generation(),
                    region: cut.region.clone(),
                    assigned: cut.material.clone(),
                    edit: Edit::Stock(cut),
                });
                text
            }
        };
        w.set(show, Arc::from(text));
    });
    let (v, ed) = (view.clone(), editor.clone());
    look::button(w, row, "Confirm actual cut", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let Some(proposal) = held.borrow_mut().take() else {
            return v.say(w, "Preview the measured cut first.");
        };
        w.set(show, Arc::from("No cut previewed."));
        let path = target(&shared, &ed, &look::field_text(w, part));
        let values = fields.map(|f| look::field_text(w, f));
        let now = path.and_then(|p| prepare(&shared.session.borrow(), &p, values));
        if !proposal.current(&shared) || now.map(Edit::Stock).as_ref() != Ok(&proposal.edit) {
            return v.say(w, "The project or the cut changed. Preview the cut again.");
        }
        super::super::super::apply_edit(w, &v, &shared, "Confirm actual cut", proposal.edit);
    });
    look::status(w, section, "Cut preview", move |w| w.get(show));
    let v = view.clone();
    look::status(w, section, "Actual stock", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        let result = notes(&shared.session.borrow());
        match result {
            Ok(lines) if lines.is_empty() => Arc::from("No confirmed cuts."),
            Ok(lines) => Arc::from(lines.join(" | ")),
            Err(why) => Arc::from(why),
        }
    });
}
