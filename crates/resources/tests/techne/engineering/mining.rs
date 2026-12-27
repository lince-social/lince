use std::collections::{BTreeMap, BTreeSet};

use lince_resources::{Library, publication::Publication};

use crate::techne::fixture::{
    assert_local_targets, checked_entries, external_references, learning_edges, python_examples,
    reachable_nodes, records_by_slug, relocate, selected_nodes, trails,
};

pub(crate) fn run() {
    let trails = trails();
    let directory = trails.join("techne/hephaestus/engineering/mining-and-mineral-engineering");
    let expected_documents = [
        directory.clone(),
        trails.join("techne/gaia/earth/mineralogy-and-petrology"),
        trails.join("techne/gaia/earth/geology"),
        trails.join("techne/hephaestus/inquiry/quantitative-literacy"),
        trails.join("techne/hephaestus/inquiry/metrology"),
        trails.join("techne/hephaestus/inquiry/reproducible-computation"),
        trails.join("techne/hephaestus/chemistry/general-chemistry"),
    ]
    .iter()
    .map(|path| Publication::files(path).unwrap().len())
    .sum::<usize>();
    let temporary = tempfile::tempdir().unwrap();
    let library = Library::new(temporary.path().join("library"));
    let publication = checked_entries(
        &library,
        &directory,
        expected_documents,
        "Mining-and-mineral-engineering.lingua",
        &[
            "planning/An-exhaustively-checkable-small-mine-schedule.lingua",
            "processing/Flotation-kinetics-residence-time-and-parameter-evidence.lingua",
            "research/Advanced-waste-water-tailings-and-closure-study.lingua",
            "sources/Tratamento-de-Minerios-CETEM.lingua",
        ],
    );
    let records = records_by_slug(&publication);
    assert_eq!(
        records["mining-and-mineral-engineering"].uid,
        "r_22HJPS3RTK5EX1J55YJP75PHYA"
    );
    let predicates = [
        "quantitative-literacy",
        "metrology",
        "reproducible-computation",
        "general-chemistry",
        "geology",
        "mineralogy-and-petrology",
        "mining-and-mineral-engineering",
    ];
    let routes: BTreeMap<_, _> = predicates
        .into_iter()
        .map(|predicate| (predicate, learning_edges(&publication, predicate)))
        .collect();
    let edges = &routes["mining-and-mineral-engineering"];
    let mut expected: BTreeSet<_> = publication
        .documents
        .iter()
        .filter(|document| {
            document
                .uri
                .contains("/techne/hephaestus/engineering/mining-and-mineral-engineering/")
        })
        .filter(|document| !document.uri.contains("/sources/"))
        .flat_map(|document| &document.project.records)
        .filter(|record| record.slug.as_deref() != Some("mine-sources"))
        .map(|record| record.uid.clone())
        .collect();
    for (shared, continuation, original) in [
        ("geo-maps", "mine-survey", "geology"),
        ("met-sampling-target", "mine-sampling", "metrology"),
        (
            "mp-liberation",
            "mine-geometallurgy",
            "mineralogy-and-petrology",
        ),
        (
            "rc-numericaltests",
            "mine-schedule-example",
            "reproducible-computation",
        ),
        ("geo-stress-strain", "mine-rock-mass", "geology"),
        ("geo-groundwater-flow", "mine-dewatering", "geology"),
        ("ql-balances", "mine-flowsheet", "quantitative-literacy"),
        (
            "mp-tailings",
            "mine-waste-geochemistry",
            "mineralogy-and-petrology",
        ),
    ] {
        let uid = records[shared].uid.clone();
        expected.insert(uid.clone());
        assert!(edges.contains(&(uid.clone(), records[continuation].uid.clone())));
        assert!(routes[original].iter().any(|(from, _)| *from == uid));
        assert!(
            records[shared]
                .body
                .contains("Continue in mining and mineral engineering:")
        );
    }
    let selected = selected_nodes(edges);
    assert_eq!(selected, expected);
    assert_eq!(
        reachable_nodes(&records["mining-and-mineral-engineering"].uid, edges),
        selected
    );
    assert_eq!(selected.len(), 116);
    for excluded in [
        "quantitative-literacy",
        "metrology",
        "reproducible-computation",
        "general-chemistry",
        "geology",
        "mineralogy-and-petrology",
        "mine-sources",
        "mine-psu",
        "mine-haul-road-manual",
    ] {
        assert!(!selected.contains(&records[excluded].uid));
    }
    for (predicate, route) in &routes {
        if *predicate != "mining-and-mineral-engineering" {
            assert!(edges.is_disjoint(route));
        }
    }
    let examples = |publication: &Publication| {
        python_examples(
            publication,
            &[
                ("mine-schedule-example", "mine_schedule.py"),
                ("mine-network-example", "ventilation_network.py"),
                ("mine-balance-example", "two_products.py"),
            ],
        )
    };
    let original_examples = examples(&publication);
    assert_eq!(original_examples.len(), 3);
    let references = external_references(&publication);
    assert!(!references.is_empty());
    assert!(!directory.join("books").exists());
    assert!(!directory.join("views").exists());
    let (reopened, moved) = relocate(&publication, &library, temporary.path());
    assert_eq!(reopened.documents.len(), expected_documents);
    assert_eq!(external_references(&reopened), references);
    assert_eq!(examples(&reopened), original_examples);
    for (predicate, original) in routes {
        assert_eq!(learning_edges(&reopened, predicate), original);
    }
    assert_local_targets(&reopened, |assertion| {
        predicates.contains(&assertion.predicate.as_str())
    });
    assert!(!moved.join("files").exists());
}
