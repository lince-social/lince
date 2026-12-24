//! Family limits, orderable variants and readings on a single physical
//! installation have different scopes. Resolve every asset against the
//! project's own KiCad tables, with no supplier connection.
use super::super::{apply_edit, studies::forms};
use super::*;
use lince_ailuros_project::session::{Session, sha256_hex};
use lince_ecad::{
    catalogue::{ArtifactKind as Kind, Permission as Permit, Rights, component::*},
    kicad::{component as parts, symbol::Symbol},
};
use lince_mixed_signal::behavior::{self as model, Analysis};
use std::collections::BTreeSet;

type Fields = [String; 10];
pub(super) struct Snapshot {
    pub part: lince_ecad::Part,
    pub symbol: Symbol,
    pub footprint: String,
    pub assets: Vec<Asset>,
    pub analysis: String,
}
fn linked(s: &Session, symbol: &Symbol) -> Result<Vec<Analysis>, String> {
    let property = |k: &str| symbol.property(k).map(|p| p.value.as_str());
    let (file, revision) = property(parts::MODEL_PROPERTY)
        .and_then(|p| p.rsplit_once('#'))
        .ok_or("No simulation model linked")?;
    let bytes = s.bytes_of(file).ok_or_else(|| format!("Missing {file}"))?;
    if property(parts::MODEL_DIGEST_PROPERTY) != Some(sha256_hex(bytes).as_str()) {
        return Err(format!("Review the pinned bytes for {file}"));
    }
    let d = model::parse(bytes).map_err(|e| format!("{file} · {e}"))?;
    if d.revision != revision {
        return Err("Linked model revision differs".into());
    }
    d.check(&model::Limits::default())
        .map_err(|e| e.to_string())?;
    if !d.missing().is_empty() {
        return Err("Model has undeclared inputs".into());
    }
    let mut seen = BTreeSet::new();
    let ports = property(parts::MODEL_PINS_PROPERTY)
        .ok_or("No model terminal mapping")?
        .split(',')
        .map(|pair| {
            let (pin, p) = pair.split_once('=').ok_or("Unmapped model port")?;
            symbol.pin(pin).ok_or("Model pin absent from the symbol")?;
            if !seen.insert(pin) {
                return Err(format!("Pin {pin} is mapped more than once."));
            }
            Ok::<_, String>(p)
        })
        .collect::<Result<Vec<_>, _>>()?;
    d.check_terminals(&ports).map_err(|e| e.to_string())?;
    Ok(d.analyses)
}
fn asset(kind: Kind, path: String, digest: Option<String>, revision: Option<&str>) -> Asset {
    Asset {
        kind,
        path,
        revision: revision
            .map(str::to_owned)
            .unwrap_or_else(|| digest.clone().unwrap_or_else(|| "missing".into())),
        digest,
        attribution: "unknown".into(),
        evidence: "unverified".into(),
        rights: Rights {
            license: None,
            local_use: Permit::NotStated,
            redistribute: Permit::NotStated,
        },
        modify: Permit::NotStated,
        manufacture: Permit::NotStated,
    }
}
pub(super) fn files(s: &Session) -> BTreeMap<String, Vec<u8>> {
    s.sources()
        .iter()
        .filter_map(|(path, f)| {
            path.strip_prefix(ELECTRONICS)
                .map(|name| (name.to_string(), f.bytes.clone()))
        })
        .collect()
}
pub(super) fn snapshot(s: &Session, id: &str) -> Result<Snapshot, String> {
    let files = files(s);
    let (source, symbol, definition) = parts::local_symbol(&files, id)?;
    let footprint = parts::footprint_of(&symbol, id);
    let part = parts::local_part(&files, id, &footprint)?;
    let mut assets = vec![asset(
        Kind::Symbol,
        format!("{ELECTRONICS}{source}"),
        Some(sha256_hex(definition.as_bytes())),
        None,
    )];
    if !footprint.is_empty() {
        let (file, _) = parts::local_footprint(&files, &footprint)?;
        assets.push(asset(
            Kind::Footprint,
            format!("{ELECTRONICS}{file}"),
            Some(sha256_hex(&files[&file])),
            None,
        ))
    }
    for (key, kind) in [
        (parts::SOLID_PROPERTY, Kind::Model3d),
        (parts::MODEL_PROPERTY, Kind::Simulation),
    ] {
        if let Some(p) = symbol.property(key) {
            let (path, rev) = if kind == Kind::Simulation {
                p.value
                    .rsplit_once('#')
                    .map_or((p.value.as_str(), None), |(f, r)| (f, Some(r)))
            } else {
                (p.value.as_str(), None)
            };
            assets.push(asset(
                kind,
                path.into(),
                s.bytes_of(path).map(sha256_hex),
                rev,
            ))
        }
    }
    let analysis = match linked(s, &symbol) {
        Ok(set) => [Analysis::Dc, Analysis::Transient]
            .map(|a| {
                format!(
                    "{a} {}",
                    if set.contains(&a) {
                        "declared"
                    } else {
                        "unavailable"
                    }
                )
            })
            .join(" · "),
        Err(e) => format!("DC and transient unavailable · {e}"),
    };
    Ok(Snapshot {
        part,
        symbol,
        footprint,
        assets,
        analysis,
    })
}
/// Resolve the evidence against the scene once for the entire record. A saved value
/// alone cannot establish that a measurement belongs to the claimed installation.
struct Readings<'a> {
    by_key: BTreeMap<(&'a str, u64, &'a str), Option<(
        lince_scene::ids::SlotId, &'a lince_scene::doc::mount::RatingReading,
    )>>,
}
impl<'a> Readings<'a> {
    fn new(s: &'a Session) -> Self {
        let mut by_key = BTreeMap::new();
        for (&slot, placement) in &s.scene().placements {
            for m in &placement.service.ratings {
                by_key.entry((&*m.unit, m.at, &*m.quantity))
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some((slot, m)));
            }
        }
        Self { by_key }
    }

    fn observation(
        &self, serial: &str, at: u64, quantity: &str, conditions: &str, uncertainty: &str,
    ) -> Result<Observation, String> {
        let (slot, m) = self.by_key.get(&(serial, at, quantity)).ok_or_else(|| {
            format!("No {quantity} on {serial} at {at}. Record the physical reading first")
        })?.ok_or("Ambiguous unit reading at that time")?;
        Ok(Observation {
            serial: serial.to_owned(),
            slot: slot.to_string(),
            at,
            quantity: quantity.to_owned(),
            value: m.value.to_string(),
            unit: m.symbol.to_string(),
            source: m.source.to_string(),
            conditions: conditions.into(),
            uncertainty: uncertainty.into(),
        })
    }
}

pub(super) fn current(s: &Session, r: &Record) -> Result<Snapshot, String> {
    if !r.measured.is_empty() {
        let readings = Readings::new(s);
        for m in &r.measured {
            let actual = readings.observation(
                &m.serial, m.at, &m.quantity, &m.conditions, &m.uncertainty,
            )?;
            if &actual != m {
                return Err(format!(
                    "The {} reading on {} at {} differs from the physical history",
                    m.quantity, m.serial, m.at
                ));
            }
        }
    }
    let snap = snapshot(s, &r.symbol)?;
    if snap.assets.len() != r.assets.len() {
        return Err(format!("{} asset set changed", r.id));
    }
    for asset in &snap.assets {
        let a = r.asset(asset.kind).ok_or("An asset was added")?;
        if a.digest != asset.digest || a.path != asset.path {
            return Err(format!(
                "{} {} changed. Record a new revision",
                r.symbol,
                a.kind.name()
            ));
        }
    }
    Ok(snap)
}
fn rows<const N: usize>(text: &str) -> Result<Vec<[&str; N]>, String> {
    text.split(';')
        .filter(|r| !r.trim().is_empty())
        .map(|r| {
            r.split('|')
                .map(str::trim)
                .collect::<Vec<_>>()
                .try_into()
                .map_err(|_| format!("Give {N} fields separated by | in {r}"))
        })
        .collect()
}
fn permit(word: &str) -> Result<Permit, String> {
    match word {
        "yes" => Ok(Permit::Allowed),
        "no" => Ok(Permit::Denied),
        "?" => Ok(Permit::NotStated),
        _ => Err("Each permission takes yes, no or ?".into()),
    }
}
fn say(p: Permit) -> &'static str {
    match p {
        Permit::Allowed => "yes",
        Permit::Denied => "no",
        Permit::NotStated => "?",
    }
}
fn asset_name(k: Kind) -> &'static str {
    match k {
        Kind::Symbol => "symbol",
        Kind::Footprint => "footprint",
        Kind::Model3d => "solid",
        Kind::Simulation => "simulation",
    }
}
fn read_asset(rows_text: &str, assets: &mut [Asset]) -> Result<(), String> {
    let mut used = BTreeSet::new();
    for [name, rev, author, license, rights, evidence] in rows(rows_text)? {
        let a = assets
            .iter_mut()
            .find(|a| asset_name(a.kind) == name)
            .ok_or_else(|| format!("No linked {name}"))?;
        if !used.insert(name) {
            return Err(format!("Repeated terms for {name}"));
        }
        let p = rights
            .split_whitespace()
            .map(permit)
            .collect::<Result<Vec<_>, _>>()?;
        let [local, modify, make, share] = p.as_slice() else {
            return Err(
                "Give local use, modification, manufacture and redistribution separately".into(),
            );
        };
        if a.kind == Kind::Simulation && a.revision != rev {
            return Err(format!("Simulation revision must be {}", a.revision));
        }
        a.revision = rev.into();
        a.attribution = author.into();
        a.rights = Rights {
            license: (license != "?" && !license.is_empty()).then(|| license.into()),
            local_use: *local,
            redistribute: *share,
        };
        a.modify = *modify;
        a.manufacture = *make;
        a.evidence = evidence.into();
    }
    Ok(())
}

pub(super) fn parse(
    s: &Session,
    [
        id,
        symbol,
        family,
        revision,
        manufacturer,
        reference,
        function,
        variants,
        specs,
        terms,
    ]: Fields,
    observations: &str,
) -> Result<Record, String> {
    let symbol = if symbol.contains(':') {
        symbol
    } else {
        format!("{LIBRARY}:{symbol}")
    };
    let mut assets = snapshot(s, &symbol)?.assets;
    read_asset(&terms, &mut assets)?;
    let mut orders = vec![];
    for [code, package, qty, source] in rows(&variants)? {
        let available = match qty {
            "?" => Availability::Unknown,
            "retired" => Availability::Discontinued,
            n => Availability::Stock(n.parse().map_err(|_| "Stock takes a count, ? or retired")?),
        };
        orders.push(Order {
            code: code.into(),
            package: package.into(),
            available,
            source: source.into(),
        });
    }
    let mut ratings = vec![];
    for [
        code,
        name,
        limit,
        value,
        unit,
        tolerance,
        conditions,
        source,
    ] in rows(&specs)?
    {
        let bound = match limit {
            "min" => Bound::Minimum,
            "max" => Bound::Maximum,
            "nominal" => Bound::Nominal,
            _ => return Err("Choose min, max or nominal for this supplier rating".into()),
        };
        let value = forms::number(value)?;
        let tolerance = if tolerance == "?" {
            None
        } else if let Some(percent) = tolerance.strip_suffix('%') {
            Some(forms::number(percent)? * value.abs() / 100.)
        } else {
            Some(forms::number(tolerance)?)
        };
        ratings.push(Rating {
            variant: (code != "*").then(|| code.to_owned()),
            quantity: name.into(),
            bound,
            value,
            unit: unit.into(),
            tolerance,
            conditions: conditions.into(),
            source: source.into(),
        })
    }
    let mut measured = vec![];
    let mut readings = None;
    for [serial, time, quantity, conditions, uncertainty] in rows(observations)? {
        let at = time
            .parse::<u64>()
            .map_err(|_| "Give the measurement time from Physical units")?;
        if uncertainty != "?" && forms::number(uncertainty)? < 0. {
            return Err("Measurement uncertainty cannot be negative".into());
        }
        let index = readings.get_or_insert_with(|| Readings::new(s));
        measured.push(index.observation(serial, at, quantity, conditions, uncertainty)?);
    }
    let r = Record {
        schema: SCHEMA.into(),
        id,
        symbol,
        family,
        revision,
        manufacturer,
        reference,
        function,
        orders,
        ratings,
        measured,
        assets,
    };
    r.check()?;
    Ok(r)
}
pub(super) fn read(s: &Session, id: &str) -> Result<Record, String> {
    let file = path(id)?;
    Record::read(
        &file,
        s.bytes_of(&file)
            .ok_or_else(|| format!("No component record {id}"))?,
    )
}
fn edit(s: &Session, r: &Record) -> Result<Edit, String> {
    let file = path(&r.id)?;
    if s.bytes_of(&file).is_some() {
        return Err("Give a new record name to keep the previous revision".into());
    }
    r.check()?;
    current(s, r)?;
    Ok(Edit::Source {
        path: file,
        bytes: serde_json::to_vec_pretty(r).map_err(|e| e.to_string())?,
    })
}

fn fields(r: &Record) -> (Fields, String) {
    let join = |rows: Vec<String>| rows.join("; ");
    let orders = join(
        r.orders
            .iter()
            .map(|o| {
                let available = match o.available {
                    Availability::Unknown => "?".into(),
                    Availability::Discontinued => "retired".into(),
                    Availability::Stock(n) => n.to_string(),
                };
                format!("{}|{}|{available}|{}", o.code, o.package, o.source)
            })
            .collect(),
    );
    let specs = join(
        r.ratings
            .iter()
            .map(|v| {
                format!(
                    "{}|{}|{}|{}|{}|{}|{}|{}",
                    v.variant.as_deref().unwrap_or("*"),
                    v.quantity,
                    v.bound.label(),
                    v.value,
                    v.unit,
                    v.tolerance.map(|n| n.to_string()).as_deref().unwrap_or("?"),
                    v.conditions,
                    v.source
                )
            })
            .collect(),
    );
    let rights = join(
        r.assets
            .iter()
            .map(|a| {
                format!(
                    "{}|{}|{}|{}|{} {} {} {}|{}",
                    asset_name(a.kind),
                    a.revision,
                    a.attribution,
                    a.rights.license.as_deref().unwrap_or("?"),
                    say(a.rights.local_use),
                    say(a.modify),
                    say(a.manufacture),
                    say(a.rights.redistribute),
                    a.evidence
                )
            })
            .collect(),
    );
    let measured = join(
        r.measured
            .iter()
            .map(|m| {
                format!(
                    "{}|{}|{}|{}|{}",
                    m.serial, m.at, m.quantity, m.conditions, m.uncertainty
                )
            })
            .collect(),
    );
    (
        [
            r.id.clone(),
            r.symbol.clone(),
            r.family.clone(),
            r.revision.clone(),
            r.manufacturer.clone(),
            r.reference.clone(),
            r.function.clone(),
            orders,
            specs,
            rights,
        ],
        measured,
    )
}
fn describe(s: &Session, r: &Record) -> String {
    let mut lines = vec![format!(
        "{} · {} revision {} · {} {} · {}",
        r.symbol, r.family, r.revision, r.manufacturer, r.reference, r.function
    )];
    for o in &r.orders {
        lines.push(format!(
            "{} · {} · {:?} · {}",
            o.code, o.package, o.available, o.source
        ))
    }
    for v in &r.ratings {
        let tolerance = v
            .tolerance
            .map(|n| format!("±{n} {}", v.unit))
            .unwrap_or_else(|| "tolerance unknown".into());
        lines.push(format!(
            "Supplier {} · {} {} {} {} {tolerance} · {} · {}",
            v.variant.as_deref().unwrap_or("family"),
            v.quantity,
            v.bound.label(),
            v.value,
            v.unit,
            v.conditions,
            v.source
        ))
    }
    for m in &r.measured {
        lines.push(format!(
            "Measured only on {} at {} · {} {} ±{} {} · {} · {}",
            m.serial, m.at, m.quantity, m.value, m.uncertainty, m.unit, m.conditions, m.source
        ))
    }
    for a in &r.assets {
        lines.push(format!(
            "{} · {} · {}",
            a.path,
            a.terms(),
            a.digest.as_deref().unwrap_or("missing")
        ))
    }
    match current(s, r) {
        Ok(snap) => lines.push(format!(
            "{} · {}",
            if snap.footprint.is_empty() {
                "Lead placement only"
            } else {
                "Symbol and footprint placeable"
            },
            snap.analysis
        )),
        Err(why) => lines.push(format!("Historical revision · {why}")),
    }
    lines.join(" | ")
}
pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let b = group(w, section, "Component ratings");
    for help in [
        "Choose an accepted symbol. Save a new record name for each revision. Use | between columns and semicolons between rows.",
        "Order codes take code | package | stock count, ? or retired | availability source and date.",
        "Supplier ratings take order code or * for family | quantity | min, max or nominal | value | unit | ± amount, percent or ? | operating conditions | source. Enter the amount without a sign.",
        "For one unit, give serial | reading time | quantity | conditions | absolute uncertainty or ?. The reading and instrument come from Physical units.",
        "Each asset takes symbol, footprint, solid or simulation | revision | attribution | license | local modify make share | evidence. State each permission as yes, no or ?. Missing evidence stays unknown.",
    ] {
        caption(w, b, help);
    }
    let row = look::wrap_row(w, b);
    let fields_ui = [
        ("Component record", 138.),
        ("Accepted symbol", 151.),
        ("Supplier family", 140.),
        ("Part revision", 100.),
        ("Manufacturer", 132.),
        ("Manufacturer reference", 154.),
        ("Component function", 165.),
        ("Order codes", 275.),
        ("Supplier ratings", 308.),
        ("Asset permissions", 321.),
    ]
    .map(|(label, width)| forms::input(w, row, label, "", width));
    let readings = forms::input(w, row, "Unit readings", "", 250.);
    let row = look::wrap_row(w, b);
    for action in [
        "Inspect linked assets",
        "Save component record",
        "Load component record",
    ] {
        let v = view.clone();
        look::button(w, row, action, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let values = fields_ui.map(|f| forms::text(w, f).trim().to_owned());
            if action == "Load component record" {
                let record = read(&shared.session.borrow(), &values[0]);
                match record {
                    Ok(r) => {
                        let (values, m) = fields(&r);
                        for (id, x) in fields_ui.into_iter().zip(values) {
                            w.set_field_text(id, &x)
                        }
                        w.set_field_text(readings, &m);
                        v.say(w, describe(&shared.session.borrow(), &r))
                    }
                    Err(e) => v.say(w, e),
                }
                return;
            }
            if action == "Inspect linked assets" {
                let name = if values[1].contains(':') {
                    values[1].clone()
                } else {
                    format!("{LIBRARY}:{}", values[1])
                };
                let result = snapshot(&shared.session.borrow(), &name).map(|snap| {
                    let linked = snap
                        .assets
                        .iter()
                        .map(|a| format!("{} {} · {}", asset_name(a.kind), a.path, a.revision))
                        .collect::<Vec<_>>()
                        .join(" | ");
                    format!("{linked} · {}", snap.analysis)
                });
                return v.say(w, result.unwrap_or_else(|e| e));
            }
            let result = {
                let s = shared.session.borrow();
                parse(&s, values, &forms::text(w, readings)).and_then(|r| edit(&s, &r))
            };
            match result {
                Ok(e) => apply_edit(w, &v, &shared, action, e),
                Err(e) => v.say(w, e),
            }
        });
    }
    let v = view.clone();
    look::status(w, b, "Stored component ratings", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        let s = shared.session.borrow();
        let names = s
            .sources()
            .keys()
            .filter_map(|p| p.strip_prefix(PREFIX)?.strip_suffix(SUFFIX))
            .collect::<Vec<_>>();
        let name = forms::text(w, fields_ui[0]);
        let text = read(&s, name.trim())
            .map(|r| describe(&s, &r))
            .unwrap_or_default();
        Arc::from(format!("Records · {} | {text}", names.join(", ")))
    });
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use lince_ailuros_package::{Limits, read::Archive};
    use lince_ailuros_project::session::Expectation;
    pub fn divider() -> Session {
        let path = std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
        ));
        let mut input = Archive::open_path(path).unwrap();
        Session::open(&mut input, Limits::DEFAULT).unwrap().0
    }
    pub fn record(s: &mut Session, id: &str, sym: &str) -> Record {
        let r=parse(s,[id,sym,"resistive","1","maker","table-3","divider","A1|axial|17|store receipt","*|power|max|250|mW|2%|25 C|section 4; A1|resistance|nominal|1|kΩ|1%|25 C|table 8","symbol|a|author|local|yes yes yes no|terms 1; footprint|b|land designer|local|yes yes yes yes|terms 2"].map(str::to_owned),"").unwrap();
        let p = s.preview(&edit(s, &r).unwrap()).unwrap();
        s.apply(p).unwrap();
        r
    }
    #[test]
    fn only_the_original_unit_reading_supports_an_order_record() {
        use lince_ailuros_project::{scene::parse_decimal, units};
        let mut s = divider();
        let sample = record(&mut s, "base", "R_Test");
        let mut form = fields(&sample).0;
        form[0] = "bench".into();
        let project = s.project().clone();
        let (_, placements) = super::super::super::placements::place_in(
            &mut s, &project, None, "Fixture", 1,
        ).unwrap();
        let ObjectKey::Placement(slot) = placements[0].key else { panic!("expected a placement") };
        let install = units::fit(s.scene(), slot, "R-01", 100).unwrap();
        assert!(s.preview(&Edit::Scene(install)).is_err());
        let p = s.preview(&Edit::Service {
            slot,
            at: 100,
            action: lince_ailuros_project::service::Action::Fit("R-01".into()),
        }).unwrap();
        s.apply(p).unwrap();
        let claim = "R-01|110|resistance|25 C|2";
        assert!(parse(&s, form.clone(), claim).is_err());
        let reading = units::record_rating(s.scene(), slot, "resistance",
            parse_decimal("1002").unwrap(), "Ω", "DMM-5", 110).unwrap();
        let p = s.preview(&Edit::Scene(reading)).unwrap();
        s.apply(p).unwrap();
        let r = parse(&s, form, claim).unwrap();
        assert_eq!(r.measured[0].slot, slot.to_string());
        assert_eq!(r.measured[0].source, "DMM-5");
        assert_eq!(r.ratings, sample.ratings);
        let p = s.preview(&edit(&s, &r).unwrap()).unwrap();
        s.apply(p).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("measured.ailuros");
        s.save_revision(&file, Expectation::absent()).unwrap().receipt().unwrap();
        let mut a = Archive::open_path(&file).unwrap();
        let (s, _) = Session::open(&mut a, Limits::DEFAULT).unwrap();
        let saved = read(&s, "bench").unwrap();
        assert_eq!(saved, r);
        assert!(current(&s, &saved).is_ok());
        for i in 0..7 {
            let mut other = saved.clone();
            let m = &mut other.measured[0];
            match i {
                0 => m.serial = "R-02".into(),
                1 => m.slot = "other".into(),
                2 => m.at += 1,
                3 => m.quantity = "inductance".into(),
                4 => m.value = "1003".into(),
                5 => m.unit = "kΩ".into(),
                _ => m.source = "other".into(),
            }
            assert!(current(&s, &other).is_err());
            assert!(describe(&s, &other).contains("Historical revision"));
        }
    }

    #[test]
    fn supplier_limits_do_not_create_a_model() {
        let mut s = divider();
        let r = record(&mut s, "bench", "R_Test");
        assert_eq!(r.ratings[0].interval().unwrap().0, "W");
        assert!((r.ratings[1].interval().unwrap().1[0] - 990.).abs() < 1e-8);
        assert!(edit(&s, &r).is_err());
        assert!(describe(&s, &r).contains("DC and transient unavailable"));
        assert!(current(&s, &r).unwrap().part.terminals.len() == 2);
        assert_ne!(
            r.assets[0].rights.redistribute,
            r.assets[1].rights.redistribute
        );
        let (entry, _) = fields(&r);
        assert!(parse(&s, entry, "unseen|10|power|25 C|0.01").is_err());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("parts.ailuros");
        s.save_revision(&file, Expectation::absent())
            .unwrap()
            .receipt()
            .unwrap();
        let mut a = Archive::open_path(&file).unwrap();
        let (s, _) = Session::open(&mut a, Limits::DEFAULT).unwrap();
        assert_eq!(read(&s, "bench").unwrap(), r);
        assert!(current(&s, &r).is_ok());
    }
}
