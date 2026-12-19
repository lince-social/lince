//! 17, "Compare supplied energy with stored energy changes, useful mechanical work and losses over
//! the same boundary and interval. Avoid counting electrical losses a second time when they enter
//! the thermal model. Inspect residuals beside numerical tolerances and measurement uncertainty."
//!
//! Every expected answer is written here from the joules the test types: 10 J supplied, 9.2 J of
//! work and 0.8 J lost in the winding; then the winding's heat entering a thermal model that
//! stores 0.5 J and loses 0.3 J to the room.

use lince_ailuros_project::coupled::{Budget, Closure, Term};

fn budget() -> Budget {
    Budget {
        boundary: "drive and its housing".to_owned(),
        interval_s: (0., 2.),
        supplied: vec![Term::new("battery", 10.0, 0.01)],
        stored_change: Vec::new(),
        work: vec![Term::new("shaft", 9.2, 0.01)],
        losses: vec![Term::new("winding", 0.8, 0.02)],
        into_thermal: Vec::new(),
        thermal_inputs: Vec::new(),
        numerical_tolerance_j: 0.001,
    }
}

#[test]
fn a_budget_closes_counts_a_loss_once_and_reads_its_residual_against_tolerance_and_uncertainty() {
    // Supplied, work and losses over one boundary and interval.
    let checked = budget().check().expect("a budget");
    assert_eq!(checked.closure, Closure::Numerical, "{}", checked.text());
    assert!(checked.residual_j.abs() < 1e-12);
    assert!((checked.uncertainty_j - (0.0006f64).sqrt()).abs() < 1e-12);

    // The winding's heat enters the thermal model: counted there, not again as a loss.
    let thermal = Budget {
        stored_change: vec![Term::new("housing temperature rise", 0.5, 0.02)],
        losses: vec![
            Term::new("winding", 0.8, 0.02),
            Term::new("housing to room", 0.3, 0.02),
        ],
        into_thermal: vec!["winding".to_owned()],
        thermal_inputs: vec!["winding".to_owned()],
        ..budget()
    };
    let checked = thermal.check().expect("the thermal budget");
    assert_eq!(checked.closure, Closure::Numerical, "{}", checked.text());
    assert_eq!(checked.carried, ["winding"]);
    assert!(checked.text().contains("not counted again"), "{}", checked.text());

    // Counted as a loss and given to the thermal model: refused by name, not absorbed.
    let twice = Budget {
        into_thermal: Vec::new(),
        ..thermal.clone()
    };
    let refused = twice.check().expect_err("counted twice");
    assert!(refused.contains("winding") && refused.contains("counted twice"), "{refused}");
    let phantom = Budget {
        thermal_inputs: Vec::new(),
        ..thermal
    };
    assert!(phantom.check().is_err(), "a loss the thermal model never received");

    // Past the tolerance but inside twice the uncertainty, then past both.
    let near = Budget {
        work: vec![Term::new("shaft", 9.17, 0.01)],
        ..budget()
    };
    let checked = near.check().unwrap();
    assert_eq!(checked.closure, Closure::WithinUncertainty, "{}", checked.text());
    let far = Budget {
        work: vec![Term::new("shaft", 9.0, 0.01)],
        ..budget()
    };
    let checked = far.check().unwrap();
    assert_eq!(checked.closure, Closure::Open, "{}", checked.text());
    assert!(checked.text().contains("unaccounted"), "{}", checked.text());

    // The same interval or none.
    assert!(Budget { interval_s: (2., 2.), ..budget() }.check().is_err());
    assert!(
        Budget { supplied: vec![Term::new("battery", f64::NAN, 0.)], ..budget() }
            .check()
            .is_err()
    );
}
