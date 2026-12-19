//! Workspace stage 113: find a reusable part in a catalogue. The Lince parts fixture
//! (`tests/support/parts.rs`) is built in a scratch directory: a KiCad database library
//! over a read-only SQLite file, KiCad symbol and footprint files, 3D and SPICE models.
#[path = "support/parts.rs"]
mod fixture;

use lince_ecad::catalogue::{
    self, ArtifactKind, Capability, Catalogue, Distribution, Field, MappingSource, ModelPin,
    Package, Page, Permission, Presence, Quantity, Query, Range, Unit,
};
use lince_ecad::{Document, Instance, Pin, Role};
use std::path::Path;

async fn open(dir: &Path) -> Catalogue {
    let dbl = fixture::build(dir).await.unwrap();
    Catalogue::open(&dbl, fixture::profile().unwrap(), fixture::roots(dir))
        .await
        .unwrap()
}

fn keys(page: &Page) -> Vec<&str> {
    page.hits.iter().map(|h| h.entry.key.as_str()).collect()
}

fn range(name: &str, min: Option<Quantity>, max: Option<Quantity>) -> Query {
    Query {
        parameter: Some(Range {
            name: name.into(),
            min,
            max,
        }),
        ..Query::default()
    }
}

/// The completion check: a known part found by a typed parameter, fetched, placed, and its
/// locally permitted closure reopened offline; its 3D model's unstated redistribution right is
/// said explicitly.
#[tokio::test]
async fn a_known_part_is_placed_and_its_permitted_closure_reopens_offline() {
    let dir = tempfile::tempdir().unwrap();
    let mut cat = open(dir.path()).await;

    let page = cat
        .search(&range(
            "Resistance",
            Some(Quantity::new(9.5e3, Unit::Ohm)),
            Some(Quantity::new(10.5e3, Unit::Ohm)),
        ))
        .await
        .unwrap();
    assert_eq!(keys(&page), ["R-10K-0805"]);
    assert_eq!(page.matches, 1);
    let entry = &page.hits[0].entry;
    assert_eq!(entry.revision.as_deref(), Some("3"));
    assert_eq!(entry.symbol, "Lince_Passive:R");
    assert_eq!(entry.footprint, "Lince_Round:R_0805_Round");
    let r = entry.parameter("Resistance").unwrap();
    assert_eq!(r.nominal, Quantity::new(10e3, Unit::Ohm));
    assert_eq!(r.distribution, Distribution::Uniform);
    assert!((r.standard_uncertainty.unwrap() - 100.0 / 3f64.sqrt()).abs() < 1e-9);
    assert_eq!(
        (r.provenance.revision.as_str(), r.provenance.field.as_str()),
        ("3", "Resistance")
    );
    assert_eq!(r.provenance.tolerance_field.as_deref(), Some("Tolerance"));

    let fetched = cat.fetch("Resistors", "R-10K-0805").await.unwrap();
    let ins = &fetched.inspection;
    assert_eq!(ins.mapping, MappingSource::SameNumber);
    let rows: Vec<_> = ins
        .pins
        .iter()
        .map(|p| {
            (
                p.terminal,
                p.symbol_pin.as_str(),
                p.pad.as_deref(),
                p.role.clone(),
                p.model_pin.clone(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                1,
                "1",
                Some("1"),
                Some(Role::Passive),
                ModelPin::Mapped("+".into())
            ),
            (
                2,
                "2",
                Some("2"),
                Some(Role::Passive),
                ModelPin::Mapped("-".into())
            ),
        ]
    );
    let model = ins.artifacts_of(ArtifactKind::Model3d).next().unwrap();
    assert!(matches!(model.presence, Presence::Present { .. }));
    assert_eq!(model.rights.local_use, Permission::Allowed);
    assert_eq!(model.rights.redistribute, Permission::NotStated);
    assert!(ins.notices.contains(
        &"3D model Lince_Round.3dshapes/R_0805_Round.wrl: redistribution not stated".to_string()
    ));
    assert!(ins.offers(Capability::Simulation) && ins.offers(Capability::Importable));
    let part = fetched.part.clone().unwrap();
    assert_eq!(part.library, "Lince parts/Resistors/R-10K-0805");
    assert_eq!(part.version, "3");

    // Placed in the B43 circuit through a normal edit, then saved and reopened.
    let mut doc = Document::reopen(include_bytes!("fixtures/b43.json")).unwrap();
    doc.edit(1, |d| {
        catalogue::place(
            d,
            100,
            part.clone(),
            100,
            Instance::placed(
                100,
                1,
                "R7".into(),
                [20_000_000, 2_000_000],
                [24_000_000, 10_000_000],
            )
            .turned(1),
        )
    })
    .unwrap();
    let pin = Pin {
        instance: 100,
        terminal: 1,
    };
    let selected = doc.design().select(pin).unwrap();
    assert_eq!(
        (
            selected.symbol_pin,
            selected.footprint_pad,
            selected.model_pin,
            selected.net
        ),
        ("1", "1", Some("+"), None)
    );
    assert_eq!(
        selected,
        Document::reopen(&doc.save().unwrap())
            .unwrap()
            .design()
            .select(pin)
            .unwrap()
    );

    // The locally permitted closure: symbol, footprint and 3D model; the model is kept but not
    // shareable.
    let package = fetched.package();
    assert_eq!(package.files.len(), 3);
    assert_eq!(package.shareable().count(), 2);
    assert_eq!(
        package.not_shareable(),
        ["3D model Lince_Round.3dshapes/R_0805_Round.wrl: redistribution not stated"]
    );
    let saved = package.save().unwrap();
    let cat_revision = cat.revision.clone();
    cat.close().await.unwrap();
    drop(dir);

    // Offline: no catalogue, no library roots.
    let reopened = Package::reopen(&saved).unwrap();
    assert_eq!(
        serde_json::to_value(reopened.part().unwrap()).unwrap(),
        serde_json::to_value(&part).unwrap()
    );
    assert_eq!(reopened.inspection, fetched.inspection);
    assert_eq!(
        (
            reopened.entry.key.as_str(),
            reopened.catalogue_revision.as_str()
        ),
        ("R-10K-0805", cat_revision.as_str())
    );
    let mut damaged = reopened.clone();
    damaged.files[0].bytes.push(b' ');
    assert!(Package::reopen(&damaged.save().unwrap()).is_err());
}

#[tokio::test]
async fn a_missing_model_pin_and_a_denied_redistribution_are_explicit() {
    let dir = tempfile::tempdir().unwrap();
    let mut cat = open(dir.path()).await;
    let page = cat
        .search(&range(
            "Forward Voltage",
            None,
            Some(Quantity::new(2.1, Unit::Volt)),
        ))
        .await
        .unwrap();
    assert_eq!(keys(&page), ["LED-RED-0603"]);
    let led = cat.fetch("Diodes", "LED-RED-0603").await.unwrap();
    let ins = &led.inspection;
    assert_eq!(ins.mapping, MappingSource::Field);
    assert_eq!(
        (ins.pins[0].name.as_str(), &ins.pins[0].model_pin),
        ("K", &ModelPin::Missing)
    );
    assert_eq!(ins.pins[1].model_pin, ModelPin::Mapped("A".into()));
    for notice in [
        "symbol pin 1 (K) has no model pin",
        "model pin K has no symbol pin",
        "simulation model LED_Red.lib: redistribution denied",
    ] {
        assert!(ins.notices.contains(&notice.to_string()), "{notice}");
    }
    assert!(!ins.offers(Capability::Simulation));
    assert!(ins.offers(Capability::Importable));
    let part = led.part.clone().unwrap();
    assert_eq!(part.terminals[&1].model_pin, None);
    assert_eq!(part.terminals[&2].model_pin.as_deref(), Some("A"));
    let vf = led.entry.parameter("Forward Voltage").unwrap();
    assert!((vf.standard_uncertainty.unwrap() - 0.2 / 3f64.sqrt()).abs() < 1e-12);
    let package = led.package();
    assert_eq!(package.files.len(), 4);
    assert_eq!(
        package.not_shareable(),
        ["simulation model LED_Red.lib: redistribution denied"]
    );
    assert!(package.part().is_ok());
}

#[tokio::test]
async fn search_is_typed_paged_and_filtered_by_capability_and_role() {
    let dir = tempfile::tempdir().unwrap();
    let mut cat = open(dir.path()).await;
    let refused = cat
        .search(&range(
            "Resistance",
            Some(Quantity::new(1.0, Unit::Volt)),
            None,
        ))
        .await
        .unwrap_err();
    assert!(refused.contains("incompatible unit"), "{refused}");
    assert!(cat.search(&range("Capacitance", None, None)).await.is_err());
    assert!(
        cat.search(&Query {
            limit: 65,
            ..Query::default()
        })
        .await
        .is_err()
    );

    let resistors = cat
        .libraries
        .iter()
        .find(|l| l.name == "Resistors")
        .unwrap();
    assert_eq!(resistors.unavailable, ["Power (column power)"]);
    assert_eq!(resistors.rows, 3);
    let page = cat
        .search(&Query {
            library: Some("Resistors".into()),
            offset: 2,
            limit: 2,
            ..Query::default()
        })
        .await
        .unwrap();
    assert_eq!(
        (page.matches, page.hits.len(), page.truncated),
        (3, 1, false)
    );
    let last = &page.hits[0].entry;
    assert_eq!(last.key, "R-4K7-0805");
    assert_eq!(last.field("Power"), Some(&Field::Unavailable));
    assert!(
        last.unreadable
            .contains(&"Power: column unavailable".to_string())
    );

    let all = cat.search(&Query::default()).await.unwrap();
    assert_eq!(all.matches, 6);
    let simulated = cat
        .search(&Query {
            capabilities: vec![Capability::Simulation],
            ..Query::default()
        })
        .await
        .unwrap();
    assert_eq!(
        keys(&simulated),
        ["R-100K-0805", "R-10K-0805", "R-4K7-0805", "OPA2-DIP8"]
    );
    let modelled = cat
        .search(&Query {
            capabilities: vec![Capability::Model3d],
            ..Query::default()
        })
        .await
        .unwrap();
    assert_eq!(
        keys(&modelled),
        ["R-100K-0805", "R-10K-0805", "R-4K7-0805", "LED-RED-0603"]
    );
    let importable = cat
        .search(&Query {
            capabilities: vec![Capability::Importable],
            ..Query::default()
        })
        .await
        .unwrap();
    // Six: the header's square first pad is typed geometry, so it imports too.
    assert_eq!(importable.matches, 6);
    let referenced = cat
        .search(&Query {
            role: Some(Role::Reference),
            ..Query::default()
        })
        .await
        .unwrap();
    assert_eq!(keys(&referenced), ["OPA2-DIP8"]);
    let text = cat
        .search(&Query {
            text: Some("pin header".into()),
            ..Query::default()
        })
        .await
        .unwrap();
    assert_eq!(keys(&text), ["CONN-1X02-254"]);
    let package = cat
        .search(&Query {
            footprint: Some("dip-8".into()),
            ..Query::default()
        })
        .await
        .unwrap();
    assert_eq!(keys(&package), ["OPA2-DIP8"]);
}

#[tokio::test]
async fn typed_lands_and_missing_files_stay_inspectable() {
    let dir = tempfile::tempdir().unwrap();
    let mut cat = open(dir.path()).await;

    let header = cat.fetch("Connectors", "CONN-1X02-254").await.unwrap();
    // The header's square first pad is typed geometry now, not an unsupported land.
    let part = header
        .part
        .as_ref()
        .unwrap_or_else(|why| panic!("the rectangular land imports: {why}"));
    let lands: Vec<lince_ecad::Land> = part.terminals.values().map(|t| t.land()).collect();
    assert!(
        lands.contains(&lince_ecad::Land::Rect {
            size: [1_700_000, 1_700_000]
        }),
        "{lands:?}"
    );
    assert!(
        lands.contains(&lince_ecad::Land::Circle {
            diameter: 1_700_000
        }),
        "{lands:?}"
    );
    assert!(part.terminals.values().all(|t| t.drill() == 1_000_000));
    assert_eq!(header.inspection.pins.len(), 2);
    for notice in [
        "3D model Lince_Connector.3dshapes/PinHeader_1x02.wrl: file missing",
        "no simulation model declared",
    ] {
        assert!(
            header.inspection.notices.contains(&notice.to_string()),
            "{notice}"
        );
    }
    let package = header.package();
    assert!(
        package.part().is_ok(),
        "the packed closure imports the same typed lands"
    );
    assert!(package.withheld.contains(
        &"3D model Lince_Connector.3dshapes/PinHeader_1x02.wrl: file missing".to_string()
    ));

    // The op amp: package pin numbers are not the subcircuit's terminal order.
    let amp = cat.fetch("Amplifiers", "OPA2-DIP8").await.unwrap();
    let ins = &amp.inspection;
    let pins: Vec<_> = ins
        .pins
        .iter()
        .map(|p| (p.symbol_pin.as_str(), p.role.clone(), p.model_pin.clone()))
        .collect();
    assert_eq!(
        pins[2],
        ("3", Some(Role::Input), ModelPin::Mapped("INA+".into()))
    );
    assert_eq!(
        pins[3],
        ("4", Some(Role::Reference), ModelPin::Mapped("VEE".into()))
    );
    assert_eq!(
        pins[7],
        ("8", Some(Role::Supply), ModelPin::Mapped("VCC".into()))
    );
    let declared = ins
        .simulation
        .as_ref()
        .and_then(|s| s.declared_pins.clone())
        .unwrap();
    assert_eq!(
        declared,
        ["INA+", "INA-", "VCC", "VEE", "OUTA", "INB+", "INB-", "OUTB"]
    );
    assert!(
        !ins.notices
            .iter()
            .any(|n| n.contains("does not declare") || n.contains("has no"))
    );
    assert_eq!(amp.part.as_ref().unwrap().terminals.len(), 8);
    assert_eq!(
        amp.entry
            .parameter("Gain Bandwidth")
            .unwrap()
            .standard_uncertainty,
        None
    );

    // A row with no revision is pinned to the catalogue file's hash.
    let unrevised = cat.fetch("Resistors", "R-100K-0805").await.unwrap();
    assert!(unrevised.inspection.notices[0].starts_with("revision not stated"));
    assert_eq!(unrevised.part.unwrap().version, cat.revision);
    assert!(cat.fetch("Resistors", "R-1M").await.is_err());
}

#[tokio::test]
async fn the_catalogue_is_read_only_and_its_inputs_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let dbl = fixture::build(dir.path()).await.unwrap();
    let sqlite = dir.path().join("parts.sqlite");
    let before = std::fs::read(&sqlite).unwrap();
    let profile = fixture::profile().unwrap();
    let roots = fixture::roots(dir.path());
    let mut cat = Catalogue::open(&dbl, profile.clone(), roots.clone())
        .await
        .unwrap();
    cat.search(&Query::default()).await.unwrap();
    cat.fetch("Resistors", "R-10K-0805").await.unwrap();
    cat.close().await.unwrap();
    assert_eq!(std::fs::read(&sqlite).unwrap(), before);

    // A library file naming a database outside its own directory is refused.
    let text = std::fs::read_to_string(&dbl).unwrap();
    std::fs::write(&dbl, text.replace("${CWD}/parts.sqlite", "../parts.sqlite")).unwrap();
    assert!(
        Catalogue::open(&dbl, profile.clone(), roots.clone())
            .await
            .is_err()
    );
    std::fs::write(&dbl, &text).unwrap();

    // An oversized symbol library is refused; the row stays inspectable.
    let symbols = dir.path().join("symbols/Lince_Passive.kicad_sym");
    std::fs::write(&symbols, " ".repeat((1 << 20) + 1)).unwrap();
    let mut cat = Catalogue::open(&dbl, profile, roots).await.unwrap();
    let fetched = cat.fetch("Resistors", "R-10K-0805").await.unwrap();
    let symbol = fetched
        .inspection
        .artifacts_of(ArtifactKind::Symbol)
        .next()
        .unwrap();
    assert!(matches!(&symbol.presence, Presence::Refused(why) if why.contains("larger than")));
    assert!(fetched.part.is_err());
    assert!(fetched.entry.parameter("Resistance").is_some());
    cat.close().await.unwrap();
}
