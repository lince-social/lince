//! Read-only inspection of one simulated branch. All lookups stay inside a captured
//! study. No Desk, live grant, scene mutation or solver is needed to turn a page.
use lince_laboratory::geist::{
    scenarios::{Furnishing, Household},
    short,
    site::{
        Ledger, Plan, Report, Study, Tree,
        stock::{Boundary, Component, Lot, Receipt},
    },
    worker::{Capture, Evidence, Subject},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::{self, Write},
};

const ROWS: usize = 9;
const HELP: &str = "Try stock, lot 4, trees, tree 4, steps, step 3, areas, area house, area 4 5 2, costs or furniture.";

// Consume an ordered stream of rows. Render only the visible window, including for
// long transport paths. The cursor is meaningful only within the same query and trial.
struct Page {
    text: String,
    skip: usize,
    shown: usize,
    more: bool,
}

impl Page {
    fn new(label: &str, index: usize) -> Result<Self, String> {
        let skip = index.checked_mul(ROWS).ok_or("Invalid inventory page")?;
        Ok(Self {
            text: format!("{} · page {}", clean(label), index + 1),
            skip,
            shown: 0,
            more: false,
        })
    }

    fn line(&mut self, args: fmt::Arguments<'_>) {
        if self.skip > 0 {
            self.skip -= 1;
        } else if self.shown == ROWS {
            self.more = true;
        } else {
            self.shown += 1;
            self.text.push('\n');
            let start = self.text.len();
            self.text.write_fmt(args).expect("write to String");
            // A retained measurement can include a very long owner-supplied label.
            if self.text.len() > start + 240 || self.text[start..].contains(['\r', '\n']) {
                let label = clean(&self.text[start..]);
                self.text.truncate(start);
                self.text.push_str(&label);
            }
        }
    }

    fn finish(mut self, index: usize) -> Result<(String, usize), String> {
        if self.shown == 0 {
            if index != 0 {
                return Err("Inventory changed. Start again on page one.".into());
            }
            self.text
                .push_str("\nNo matching records in the captured plan.");
        }
        if self.more {
            self.text.push_str("\nMore rows on the next page.");
        }
        Ok((self.text, if self.more { index + 1 } else { 0 }))
    }
}

fn clean(label: &str) -> String {
    let mut end = label.len().min(240);
    while !label.is_char_boundary(end) {
        end -= 1;
    }
    let mut result = label[..end].replace(['\r', '\n'], " ");
    if end < label.len() {
        result.push('…');
    }
    result
}

struct Inventory<'a> {
    study: &'a Study,
    report: &'a Report,
    plan: &'a Plan,
    ledger: &'a Ledger,
    household: Option<&'a Household>,
}

fn id(text: &str) -> Result<u64, String> {
    text.trim_start_matches('#')
        .parse::<u64>()
        .ok()
        .filter(|n| *n != 0)
        .ok_or_else(|| "Use a positive lot, tree or step number.".into())
}

pub(super) fn inspect(
    c: &Capture,
    index: usize,
    query: &str,
    page: usize,
) -> Result<(String, usize), String> {
    if query.len() > 160 || c.report.ticket != c.input.ticket {
        return Err("Query too long or trial changed.".into());
    }
    let (study, report, chosen, household) = match (&c.input.subject, &c.report.evidence) {
        (Subject::Site(s), Evidence::Site(r)) => (s.as_ref(), r.as_ref(), index, None),
        // The occupied household is one candidate. Its construction choice is held
        // by the worker and need not be alternative zero in the site report.
        (Subject::Household(s), Evidence::Household(h)) if index == 0 => {
            (s.as_ref(), &h.site, h.index, Some(h.as_ref()))
        }
        _ => return Err("Run or reopen a hillside or furnished hillside first.".into()),
    };
    let plan = report
        .alternatives
        .get(chosen)
        .ok_or("No constructed alternative at this index.")?;
    if !plan.scenario.pinned_to(&study.capture)
        || plan.scenario.calibration != study.calibration
        || plan.mode != study.mode
        || !study.capture.current(
            study.calibration,
            study.grant,
            study.now_ns,
            study.max_age_ns,
        )
    {
        return Err("This construction does not match the captured survey.".into());
    }
    let inv = Inventory {
        study,
        report,
        plan,
        household,
        ledger: household.map_or(&plan.ledger, |h| &h.ledger),
    };
    let query = query.trim().to_ascii_lowercase();
    let label = if query.is_empty() {
        "overview"
    } else {
        query.as_str()
    };
    let mut out = Page::new(&format!("Plan {} · {label}", chosen + 1), page)?;
    let words: Vec<_> = query.split_whitespace().collect();
    match words.as_slice() {
        [] | ["overview"] => inv.overview(&mut out),
        ["stock"] => inv.stock(&mut out, None),
        ["trees"] => {
            for tree in &study.trees {
                inv.tree(&mut out, tree);
            }
        }
        ["tree", number] => {
            let key = id(number)?;
            let tree = study
                .trees
                .iter()
                .find(|t| t.id == key)
                .ok_or("No tree with that survey identity.")?;
            inv.tree(&mut out, tree);
            out.line(format_args!(
                "Survey {} · calibration {} · registration {} · {}",
                short(study.capture.digest), study.calibration, study.registration.revision,
                study.registration.frame
            ));
            out.line(format_args!(
                "Survey revision {} · {} source primitives · {} defects",
                tree.revision,
                tree.primitives.len(),
                tree.defects_mm.len()
            ));
            if let Some(revision) = plan.reservations.get(&key) {
                out.line(format_args!(
                    "Reserved at revision {revision} · source mask {}",
                    if plan.scenario.follows_capture(key) {
                        "unchanged"
                    } else {
                        "replaced"
                    }
                ));
                let impact = plan.impact(key);
                out.line(format_args!("{} steps need revision · {} material steps can be rescheduled · {} dependent lots",
                    impact.invalid_steps.len(), impact.independent_steps.len(), impact.derived_lots.len()));
                for chunk in impact.invalid_steps.chunks(10) {
                    out.line(format_args!("Affected steps {chunk:?}"));
                }
                for item in plan.affected_by(key) {
                    out.line(format_args!("Recheck after a change · {item}"));
                }
            } else {
                out.line(format_args!(
                    "No timber reservation. Recheck access and shade if the survey changes."
                ));
            }
            if inv.ledger.origins(key).is_empty() {
                out.line(format_args!(
                    "No measured stock entry. Missing height or profile does not imply zero mass."
                ));
            } else {
                inv.trace(&mut out, key)?;
            }
        }
        ["lot", number] => inv.trace(&mut out, id(number)?)?,
        ["areas"] => inv.areas(&mut out),
        ["area", east, north, radius] if east.parse::<f64>().is_ok() => {
            let metric = |s: &str| {
                s.parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite() && n.abs() <= 1.0e6)
                    .ok_or("Supply finite east, north and radius in metres.")
            };
            let radius = metric(radius)?;
            if radius < 0. {
                return Err("Choose a nonnegative radius.".into());
            }
            inv.near(&mut out, [metric(east)?, metric(north)?], radius)?;
        }
        ["area", name @ ..] if !name.is_empty() => {
            let key = inv.location(&name.join(" "))?;
            inv.area(&mut out, key);
            inv.stock(&mut out, Some(key));
        }
        ["steps"] => {
            for step in &plan.steps {
                out.line(format_args!(
                    "{} · {}–{} s · {} · {} trips",
                    step.id, step.from_s, step.until_s, step.label, step.trips
                ));
            }
        }
        ["step", number] => inv.step(&mut out, id(number)?)?,
        ["costs"] | ["cost"] => inv.costs(&mut out),
        ["furniture"] => inv.furniture(&mut out),
        [number] if number.trim_start_matches('#').parse::<u64>().is_ok() => {
            inv.trace(&mut out, id(number)?)?
        }
        _ => return Err(HELP.into()),
    }
    out.finish(page)
}

fn total(lot: &Lot) -> u128 {
    lot.grams.values().map(|&n| u128::from(n)).sum()
}

impl Inventory<'_> {
    fn overview(&self, out: &mut Page) {
        let p = self.plan;
        out.line(format_args!(
            "{} · {:?} · private simulation",
            p.name, p.mode
        ));
        out.line(format_args!(
            "Survey {} · {} · worst registration error {:.3} m",
            short(self.study.capture.digest),
            self.study.registration.frame,
            self.report.accuracy.worst_m
        ));
        let ctx = &self.report.context;
        out.line(format_args!(
            "Survey page {} · {} B · {} cells · {} candidates · {} omitted · {} cache hits",
            short(ctx.page_digest),
            ctx.page_bytes,
            ctx.cells,
            ctx.candidates,
            ctx.omitted,
            ctx.cache_hits
        ));
        out.line(format_args!(
            "{} standing survey records · {} protected · {} reserved",
            self.study.trees.iter().filter(|t| t.present).count(),
            self.study
                .trees
                .iter()
                .filter(|t| t.present && t.protected)
                .count(),
            p.reservations.len()
        ));
        out.line(format_args!(
            "{} steps · {} s · {} minor units · {:.1} kg m of haul",
            p.steps.len(),
            p.duration_s,
            p.cost_minor,
            p.haul_kg_m
        ));
        out.line(format_args!(
            "Ledger revision {} · {} postings · {} pending · mass audit {}",
            self.ledger.revision(),
            self.ledger.postings().len(),
            self.ledger.pending().count(),
            if self.ledger.audit().is_ok() {
                "balanced"
            } else {
                "failed"
            }
        ));
        let mut totals = BTreeMap::<Component, u128>::new();
        for lot in self.ledger.stock() {
            for (&component, &mass) in &lot.grams {
                *totals.entry(component).or_default() += u128::from(mass);
            }
        }
        out.line(format_args!("{HELP}"));
        for (component, mass) in totals {
            out.line(format_args!(
                "{component:?} · {mass} g across all locations"
            ));
        }
        for member in &p.members {
            out.line(format_args!(
                "{} · lot {} · tree {} · {} mm",
                member.name, member.lot, member.tree, member.length_mm
            ));
        }
        for panel in &p.panels {
            out.line(format_args!("{} · lot {}", panel.name, panel.lot));
        }
        if let Some(h) = self.household {
            out.line(format_args!(
                "{} imported furnishings after construction",
                h.inventory.len()
            ));
        }
    }

    fn stock(&self, out: &mut Page, area: Option<u64>) {
        for lot in self
            .ledger
            .stock()
            .filter(|l| area.is_none_or(|id| id == l.at))
        {
            let place = self
                .ledger
                .location(lot.at)
                .map_or("unknown", |l| l.name.as_str());
            out.line(format_args!(
                "Lot {} · {} · {} g · {} ({})",
                lot.id,
                lot.name,
                total(lot),
                place,
                lot.at
            ));
            if out.more {
                break;
            }
        }
    }

    fn tree(&self, out: &mut Page, t: &Tree) {
        let state = if !t.present {
            "absent"
        } else if t.protected {
            "protected"
        } else if self.plan.reservations.contains_key(&t.id) {
            "reserved"
        } else {
            "unreserved"
        };
        let [east, north, z] = t.base_m;
        let length = t
            .length_mm
            .map_or_else(|| "height unknown".to_owned(), |n| format!("{n} mm"));
        out.line(format_args!(
            "Tree {} · {state} · {length} · grade {} · ({east:.2}, {north:.2}, {z:.2}) m ± {:.3} m",
            t.id, t.grade, t.sigma_m
        ));
    }

    fn areas(&self, out: &mut Page) {
        for key in self.locations() {
            self.area(out, key);
            if out.more {
                break;
            }
        }
    }

    fn locations(&self) -> BTreeSet<u64> {
        // The public ledger enumerates occupied and recorded destinations only.
        self.ledger
            .stock()
            .map(|l| l.at)
            .chain(
                self.ledger
                    .postings()
                    .iter()
                    .flat_map(|r| r.change.outputs.iter().map(|p| p.lot.at)),
            )
            .collect()
    }

    fn location(&self, query: &str) -> Result<u64, String> {
        if let Ok(key) = id(query) {
            return self
                .ledger
                .location(key)
                .map(|_| key)
                .ok_or_else(|| "Unknown location.".into());
        }
        let term = match query {
            "house" | "home" => "installed structure",
            "pile" => "stockpile",
            _ => query,
        };
        let mut matches = self.locations().into_iter().filter(|&key| {
            self.ledger
                .location(key)
                .is_some_and(|l| l.name.to_ascii_lowercase().contains(term))
        });
        let key = matches.next().ok_or("No matching location. Try areas.")?;
        if matches.next().is_some() {
            return Err("Multiple locations match. Use an area number.".into());
        }
        Ok(key)
    }

    fn area(&self, out: &mut Page, key: u64) {
        if let Some(location) = self.ledger.location(key) {
            let mass: u128 = self.ledger.stock().filter(|l| l.at == key).map(total).sum();
            let [east, north] = location.east_north_mm.map(|x| x as f64 / 1000.);
            let limit = if location.capacity_g == u64::MAX {
                "no modeled cap".into()
            } else {
                format!("cap {} g", location.capacity_g)
            };
            out.line(format_args!(
                "{} · {} · ({east:.2}, {north:.2}) m · {mass} g · {limit} · custodian {}",
                key, location.name, location.custodian
            ));
        }
    }

    fn costs(&self, out: &mut Page) {
        let p = self.plan;
        let b = &self.study.brief;
        let earth = &p.earth;
        let support = &p.support;
        let trips: u128 = p.steps.iter().map(|s| u128::from(s.trips)).sum();
        out.line(format_args!(
            "{} of {} minor units · {} remaining",
            p.cost_minor,
            b.max_cost_minor,
            i128::from(b.max_cost_minor) - i128::from(p.cost_minor)
        ));
        out.line(format_args!(
            "{} s · {trips} trips · {} g carrying limit · {:.2} kg m",
            p.duration_s, b.carry_g, p.haul_kg_m
        ));
        out.line(format_args!(
            "Bank cut {:.3} m³ · {} g · rounding {:+.3} g",
            earth.volumes.cut_m3, earth.bank_g, earth.bank_rounding_g
        ));
        out.line(format_args!(
            "Compacted fill {:.3} m³ · {} g · rounding {:+.3} g",
            earth.volumes.fill_m3, earth.fill_g, earth.fill_rounding_g
        ));
        out.line(format_args!(
            "Loose pile {:.3} of {:.3} m³ · {} g",
            earth.pile_m3, b.stockpile_m3, earth.pile_g
        ));
        if let Some(interval) = p.soil {
            out.line(format_args!(
                "Survey and density bounds · bank {}–{} g · pile {:.3}–{:.3} m³",
                interval.bank_g[0], interval.bank_g[1], interval.pile_m3[0], interval.pile_m3[1]
            ));
        } else {
            out.line(format_args!(
                "Elevation and density uncertainty unresolved. Soil figures are nominal."
            ));
        }
        out.line(format_args!(
            "Garden {:.2} h of sun · minimum {:.2} h · {} changed drainage cells",
            p.garden_hours,
            b.min_hours,
            p.changed_flow_cells.len()
        ));
        out.line(format_args!(
            "Ridge deflection {:.2} mm · weak joint {:.2} mm · limit {:.2} mm",
            support.ridge_deflection_mm, support.weak_connection_mm, b.max_deflection_mm
        ));
        out.line(format_args!(
            "Settlement {:.2} of {:.2} mm · wind margin {:.1} N m",
            support.settlement_mm, b.max_settlement_mm, support.wind_margin_n_m
        ));
        if self.household.is_some() {
            out.line(format_args!("Construction figures precede furniture import. Added loads and purchase prices need separate review."));
        }
        for assumption in &p.assumptions {
            out.line(format_args!("{assumption}"));
        }
    }

    fn furnishings(&self) -> &[Furnishing] {
        self.household.map_or(&[], |h| h.inventory.as_slice())
    }

    fn furniture(&self, out: &mut Page) {
        let Some(h) = self.household else {
            out.line(format_args!("No furnishings in this construction branch. Run Furnished hillside for an occupied plan."));
            return;
        };
        let grams: u128 = h.inventory.iter().map(|f| u128::from(f.grams)).sum();
        out.line(format_args!(
            "Imported after {} s · {grams} g · {} lots",
            self.plan.duration_s,
            h.inventory.len()
        ));
        for item in &h.inventory {
            self.item(out, item);
        }
        out.line(format_args!(
            "Clock · {} periods · drift {:.5} s",
            h.clock.periods.len(),
            h.clock.drift_s
        ));
        out.line(format_args!(
            "Visit · {} impulses · {} flash edges · replay {} · checkpoint {}",
            h.visit.actual.visit.impulses,
            h.visit.actual.visit.override_edges.len(),
            h.visit.replay_equal,
            h.visit.checkpoint_equal
        ));
        out.line(format_args!(
            "Chair trial · parts used {:?} · remaining {:?}",
            h.chair.used, h.chair.remaining
        ));
        out.line(format_args!("Chair options use a private repair branch. Receipt masses describe the original delivery."));
    }

    fn item(&self, out: &mut Page, f: &Furnishing) {
        let [east, north, z] = f.at_m;
        let check = match f.name.as_str() {
            "Lamp and controller" => "flash edges and replay",
            "Left pendulum" | "Right pendulum" => "paired masses, impulse and replay",
            "Clock" => "period calibration and drift",
            "Chair frame" | "Seat ballast" => "chair mass and push trials",
            "Outriggers" | "Rubber feet" | "Stiffeners" => "repair options and withdrawal trials",
            _ => "placement and mass",
        };
        out.line(format_args!(
            "Lot {} · {} · {} g · ({east:.2}, {north:.2}, {z:.2}) m · recheck {check}",
            f.lot, f.name, f.grams
        ));
    }

    // Use final placements for installed parts. All remaining stock has only a
    // storage point, never a fabricated position within the storage cell.
    fn point(&self, lot: &Lot) -> Option<([f64; 2], &'static str)> {
        if let Some(f) = self.furnishings().iter().find(|f| f.lot == lot.id) {
            return Some(([f.at_m[0], f.at_m[1]], "fixture"));
        }
        if let Some(m) = self.plan.members.iter().find(|m| m.lot == lot.id) {
            return Some((
                std::array::from_fn(|i| (m.start_m[i] + m.end_m[i]) * 0.5),
                "midpoint",
            ));
        }
        if let Some(p) = self.plan.panels.iter().find(|p| p.lot == lot.id) {
            return Some(([p.centre_m[0], p.centre_m[1]], "centre"));
        }
        Some((
            self.ledger
                .location(lot.at)?
                .east_north_mm
                .map(|x| x as f64 / 1000.),
            "storage",
        ))
    }

    fn near(&self, out: &mut Page, [east, north]: [f64; 2], radius: f64) -> Result<(), String> {
        let distance = |[x, y]: [f64; 2]| (x - east).hypot(y - north);
        let cell = |[x, y]: [usize; 2]| [x as f64 + 0.5, y as f64 + 0.5];
        let [width, height] = self.study.size;
        if !(1..=256).contains(&width)
            || !(1..=256).contains(&height)
            || width * height != self.plan.terrain_m.len()
            || width * height != self.study.elevations_m.len()
        {
            return Err("Terrain and survey dimensions differ.".into());
        }
        let fully_inside = east - radius >= 0.
            && north - radius >= 0.
            && east + radius <= width as f64
            && north + radius <= height as f64;
        let scope = if fully_inside {
            "inside grid"
        } else {
            "outside cells unknown"
        };
        out.line(format_args!(
            "{} · radius {radius:.2} m · {scope} · point samples only",
            self.study.registration.frame
        ));
        for tree in &self.study.trees {
            if distance([tree.base_m[0], tree.base_m[1]]) <= radius {
                self.tree(out, tree);
            }
            if out.more {
                return Ok(());
            }
        }
        for lot in self.ledger.stock() {
            let (at, kind) = self.point(lot).ok_or("Missing storage coordinates.")?;
            let d = distance(at);
            if d <= radius {
                out.line(format_args!(
                    "Lot {} · {} · {} g · {kind} {:.2}, {:.2} m · {d:.2} m away",
                    lot.id,
                    lot.name,
                    total(lot),
                    at[0],
                    at[1]
                ));
            }
            if out.more {
                return Ok(());
            }
        }
        for step in &self.plan.steps {
            if step.route.iter().any(|&at| distance(cell(at)) <= radius) {
                out.line(format_args!(
                    "Route through area · step {} · {}",
                    step.id, step.label
                ));
            }
            if out.more {
                return Ok(());
            }
        }
        // Only changes and protected cells are relevant to a construction review.
        // Restrict the loop to the clipped bounding box of the circular query.
        let low = |x: f64| (x - radius).floor() as usize;
        let high = |x: f64, n: usize| ((x + radius).floor() as usize).saturating_add(1).min(n);
        for y in low(north)..high(north, height) {
            for x in low(east)..high(east, width) {
                if distance(cell([x, y])) > radius {
                    continue;
                }
                let i = y * width + x;
                let (old, new) = (self.study.elevations_m[i], self.plan.terrain_m[i]);
                let change = self.plan.changed_flow_cells.binary_search(&i).is_ok();
                let drain = self.study.drainage.contains(&[x, y]);
                let obstacle = self.study.obstacles.contains(&[x, y]);
                if change || drain || obstacle || new != old {
                    out.line(format_args!(
                        "Cell {x}, {y} · {old:.3} → {new:.3} m{}{}{}",
                        if change { " · drainage changed" } else { "" },
                        if drain { " · drainage corridor" } else { "" },
                        if obstacle { " · obstacle" } else { "" }
                    ));
                }
                if out.more {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    fn step(&self, out: &mut Page, key: u64) -> Result<(), String> {
        let step = self
            .plan
            .steps
            .iter()
            .find(|s| s.id == key)
            .ok_or("Unknown construction step.")?;
        out.line(format_args!(
            "{} · {} · {}–{} s",
            step.label, step.tool, step.from_s, step.until_s
        ));
        // Use the construction ledger here. A household shipment can
        // share the final inspection timestamp but happens after that step.
        let stock = self.plan.ledger.stock_at(step.until_s)?;
        out.line(format_args!(
            "At completion · {} lots · {} g across all storage points",
            stock.len(),
            stock.values().map(total).sum::<u128>()
        ));
        let direct = self
            .plan
            .steps
            .iter()
            .filter(|s| s.after.contains(&key))
            .count();
        out.line(format_args!(
            "{} trips · {} route segments · {direct} directly dependent steps",
            step.trips,
            step.route.len().saturating_sub(1)
        ));
        for prior in &step.after {
            out.line(format_args!("Requires step {prior}"));
        }
        if let Some(tx) = step.transaction {
            let receipt = self
                .ledger
                .postings()
                .iter()
                .find(|r| r.change.transaction == tx)
                .ok_or("Step points to a missing transaction.")?;
            self.receipt(out, receipt, None);
        } else {
            out.line(format_args!("No stock changed during this step."));
        }
        for s in self.plan.steps.iter().filter(|s| s.after.contains(&key)) {
            out.line(format_args!(
                "Recheck from step {} onward · {}",
                s.id, s.label
            ));
        }
        if self.household.is_some() {
            out.line(format_args!(
                "Recheck completion before admitting furnishings and replaying the visit."
            ));
        }
        for (i, path) in step.route.chunks(5).enumerate() {
            out.line(format_args!("Route cells from {} · {path:?}", i * 5 + 1));
            if out.more {
                break;
            }
        }
        Ok(())
    }

    fn receipt(&self, out: &mut Page, r: &Receipt, only: Option<u64>) {
        let change = &r.change;
        let step = self
            .plan
            .steps
            .iter()
            .find(|s| s.transaction == Some(change.transaction));
        if let Some(s) = step {
            out.line(format_args!(
                "Step {} · {} · posted at {} s",
                s.id, s.label, r.at_s
            ));
        } else {
            out.line(format_args!("Additional posting at {} s", r.at_s));
        }
        out.line(format_args!(
            "Transaction {} · branch {} · revision {} · geometry {} · {:?}",
            change.transaction, r.branch, r.revision, change.geometry, change.boundary
        ));
        for product in &change.outputs {
            let lot = &product.lot;
            let destination = self
                .ledger
                .location(lot.at)
                .map_or("unknown", |l| l.name.as_str());
            if only.is_none_or(|id| id == lot.id || product.from.iter().any(|p| p.lot == id)) {
                out.line(format_args!(
                    "Lot {} · {} · {} g → {destination} ({})",
                    lot.id,
                    lot.name,
                    total(lot),
                    lot.at
                ));
                for portion in &product.from {
                    if only.is_none_or(|id| id == lot.id || id == portion.lot) {
                        out.line(format_args!(
                            "From lot {} · {:?} · {} g",
                            portion.lot, portion.component, portion.grams
                        ));
                    }
                    if out.more {
                        return;
                    }
                }
            }
            if out.more {
                return;
            }
        }
        if matches!(
            change.boundary,
            Boundary::Export { .. } | Boundary::Remove { .. }
        ) {
            for portion in &change.inputs {
                if only.is_none_or(|id| id == portion.lot) {
                    out.line(format_args!(
                        "Removed from lot {} · {:?} · {} g",
                        portion.lot, portion.component, portion.grams
                    ));
                }
            }
        }
    }

    fn trace(&self, out: &mut Page, key: u64) -> Result<(), String> {
        let origins = self.ledger.origins(key);
        if origins.is_empty() {
            return Err("Unknown lot. Use trees to inspect unmeasured stock.".into());
        }
        if let Some(lot) = self.ledger.lot(key) {
            let destination = self
                .ledger
                .location(lot.at)
                .ok_or("Missing storage location.")?;
            out.line(format_args!(
                "Lot {key} · {} · {} · {} g ± {} g",
                lot.name,
                destination.name,
                total(lot),
                lot.uncertainty_g
            ));
            for (&component, &mass) in &lot.grams {
                out.line(format_args!(
                    "{component:?} · {mass} g · {} g available",
                    self.ledger.available(key, component)
                ));
            }
        } else {
            out.line(format_args!(
                "Lot {key} fully consumed. Quantities below refer to the postings."
            ));
        }
        for origin in origins {
            if let Some(tree) = self.study.trees.iter().find(|t| t.id == origin) {
                out.line(format_args!(
                    "Origin · tree {} at survey revision {} · {} primitives",
                    origin,
                    tree.revision,
                    tree.primitives.len()
                ));
            } else {
                let boundary = self.ledger.postings().iter().find(|r| {
                    r.change.outputs.iter().any(|p| p.lot.id == origin)
                        && matches!(
                            r.change.boundary,
                            Boundary::Import { .. } | Boundary::Create { .. }
                        )
                });
                if let Some(r) = boundary {
                    out.line(format_args!(
                        "Origin · lot {origin} · {:?}",
                        r.change.boundary
                    ));
                } else {
                    out.line(format_args!("Origin · opening lot {origin}"));
                }
            }
        }
        let destinations = self.ledger.destinations(key);
        let mut structural = false;
        for m in &self.plan.members {
            if destinations.binary_search(&m.lot).is_err() {
                continue;
            }
            structural = true;
            out.line(format_args!(
                "{} · lot {} · tree {} · {} mm · section {} × {} mm",
                m.name, m.lot, m.tree, m.length_mm, m.section_mm[0], m.section_mm[1]
            ));
            out.line(format_args!(
                "Axis {:.2?} → {:.2?} m · offcut {} mm · trim {} g · kerf {} g",
                m.start_m, m.end_m, m.offcut_mm, m.trim_g, m.kerf_g
            ));
        }
        for p in &self.plan.panels {
            if destinations.binary_search(&p.lot).is_ok() {
                structural = true;
                out.line(format_args!(
                    "{} · lot {} · centre {:.2?} m · {:?} mm",
                    p.name, p.lot, p.centre_m, p.dimensions_mm
                ));
            }
        }
        if structural {
            out.line(format_args!("Change requires a fresh cut list, support and settlement checks, installation and final inspection."));
            if self.household.is_some() {
                out.line(format_args!(
                    "Recheck floor clearances, furniture placements and the occupied visit."
                ));
            }
        }
        for item in self.furnishings() {
            if destinations.binary_search(&item.lot).is_ok() {
                self.item(out, item);
            }
        }
        for r in self.ledger.postings() {
            if r.change.inputs.iter().any(|p| p.lot == key)
                || r.change.outputs.iter().any(|p| p.lot.id == key)
            {
                self.receipt(out, r, Some(key));
            }
            if out.more {
                return Ok(());
            }
        }
        for target in destinations {
            if target == key {
                continue;
            }
            if let Some(lot) = self.ledger.lot(target) {
                out.line(format_args!(
                    "Downstream lot {target} · {} · {} g in whole lot",
                    lot.name,
                    total(lot)
                ));
            } else {
                out.line(format_args!("Downstream lot {target} · no remaining stock"));
            }
            if out.more {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_laboratory::geist::{
        goals::Ticket,
        worker::{self, InputData},
    };

    fn capture(subject: Subject) -> Capture {
        let draft = subject.draft();
        let task = subject.resolve(draft.clone()).unwrap().id().unwrap();
        let input = InputData {
            subject,
            draft,
            ticket: Ticket {
                task,
                epoch: 1,
                trial: 1,
            },
        };
        let report = worker::run(&input, || false).unwrap();
        Capture {
            input,
            report,
            elapsed_ms: 0,
            enforcement: "in-process fixture".into(),
        }
    }

    fn pages(c: &Capture, query: &str) -> String {
        let mut text = String::new();
        let mut page = 0;
        loop {
            let (rows, next) = inspect(c, 0, query, page).unwrap();
            assert!(rows.len() < 4096);
            text.push_str(&rows);
            text.push('\n');
            if next == 0 {
                return text;
            }
            assert_eq!(page + 1, next);
            assert!(next < 128);
            page = next;
        }
    }

    #[test]
    fn follow_a_spent_tree_to_the_installed_beam_and_back() {
        let c = capture(Subject::Site(Box::default()));
        let Evidence::Site(r) = &c.report.evidence else {
            unreachable!()
        };
        let beam = &r.alternatives[0].members[0];
        let trace = pages(&c, "tree 4");
        assert!(trace.contains("fully consumed"));
        assert!(trace.contains(&format!("Ridge · lot {}", beam.lot)));
        assert!(trace.contains("canopy shade"));
        let installed = pages(&c, &format!("lot {}", beam.lot));
        assert!(installed.contains("Origin · tree 4"));
        assert!(installed.contains("21000 g"));
        assert!(installed.contains("offcut 192 mm"));
        assert!(pages(&c, "area house").contains("Ridge"));
        assert!(pages(&c, "area 2.5 3.5 0.25").contains("Tree 4"));
        assert!(pages(&c, "step 1").contains("Green stem"));
        assert!(pages(&c, "costs").contains("19200000 g"));
        assert!(pages(&c, "tree 3").contains("No measured stock"));
        assert!(inspect(&c, 0, "area 2 3 NaN", 0).is_err());
        assert!(inspect(&c, 0, "step 1", usize::MAX).is_err());
        assert!(inspect(&c, r.alternatives.len(), "stock", 0).is_err());
    }

    #[test]
    #[ignore = "full furnished hillside including load and visit simulations"]
    fn furnishings_have_one_delivery_and_keep_household_selection() {
        let c = capture(Subject::Household(Box::default()));
        let Evidence::Household(h) = &c.report.evidence else {
            unreachable!()
        };
        let items = pages(&c, "furniture");
        let clock = h.inventory.iter().find(|f| f.name == "Clock").unwrap();
        assert!(items.contains("period calibration"));
        let trace = pages(&c, &clock.lot.to_string());
        assert!(trace.contains("Origin · lot"));
        assert!(trace.contains("Import"));
        assert!(trace.contains("period calibration"));
        assert!(inspect(&c, 1, "stock", 0).is_err());
    }
}
