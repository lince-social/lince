use lince_ailuros_package::{Inventory, Item};
use lince_ailuros_project::{
    dependencies::{Decision, Obligation, ObligationKind, Review},
    logic::{Programming, Rebuild, STEPS, independence},
};

#[test]
fn secondary_license_service_or_changed_readback_blocks_the_selected_route() {
    let image = "a".repeat(64);
    let files = "b".repeat(64);
    let build = Rebuild {
        study: "adder".into(),
        source: files.clone(),
        target: "iCE40HX8K-CT256".into(),
        image: image.clone(),
        tools: STEPS
            .iter()
            .map(|id| (id.to_string(), files.clone()))
            .collect(),
    };
    let mut obs = Programming {
        id: "proof".into(),
        study: "adder".into(),
        operator: "owner".into(),
        recorded: "bench day".into(),
        serial: "hx".into(),
        programmer: "programming".into(),
        programmer_sha256: files.clone(),
        image_sha256: image.clone(),
        readback_sha256: image.clone(),
        offline: true,
        method: "external verification".into(),
        tile_run: "tile".into(),
        energy_run: "power".into(),
    };
    let mut inv = Inventory::new(
        STEPS
            .iter()
            .map(|&step| Item {
                affects: vec![format!("fpga.adder.{step}")],
                alternative: None,
                digest_scope: None,
                id: step.into(),
                included: step == "core",
                kind: "fixture".into(),
                license: "ISC".into(),
                origin: "fixture".into(),
                reason: None,
                redistribution: "permitted".into(),
                revision: build.target.clone(),
                sha256: Some(files.clone()),
                source: "fixture".into(),
            })
            .collect(),
    );
    let mut helper = inv.items[6].clone();
    helper.id = "signer".into();
    inv.items.push(helper);
    let mut review = Review::from_inventory(&inv);
    for step in STEPS {
        review.record(Decision::accept(step, "operator")).unwrap()
    }
    assert!(independence(&inv, &review, &build, &obs).is_err());
    review
        .record(Decision::accept("signer", "operator"))
        .unwrap();
    assert!(independence(&inv, &review, &build, &obs).is_ok());
    obs.offline = false;
    assert!(independence(&inv, &review, &build, &obs).is_err());
    obs.offline = true;
    obs.readback_sha256 = "c".repeat(64);
    assert!(independence(&inv, &review, &build, &obs).is_err());
    obs.readback_sha256 = image;
    let mut restricted = Decision::accept("signer", "operator");
    restricted.obligations.push(Obligation::new(
        ObligationKind::Account,
        &["fpga.adder.bitstream"],
        "Requires a vendor license server.",
    ));
    review.record(restricted).unwrap();
    assert!(
        independence(&inv, &review, &build, &obs)
            .unwrap_err()
            .contains("signer")
    );
}
