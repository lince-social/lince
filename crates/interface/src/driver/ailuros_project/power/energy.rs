//! The Inspector's measured energy balance, kept with the selected experiment.
use super::*;
use lince_ailuros_project::coupled::{Budget, Term};

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, experiment: NodeIdx) {
    caption(w, section, "Measured energy for the experiment above");
    let row = look::wrap_row(w, section);
    let boundary = field(w, row, "Energy boundary", "", 200.);
    let start = field(w, row, "From (s)", "", 70.);
    let end = field(w, row, "Until (s)", "", 70.);
    let tolerance = field(w, row, "Numerical tolerance (J)", "", 100.);
    caption(
        w,
        section,
        "Enter name=joules,uncertainty (1σ). Separate terms with ;",
    );
    let row = look::wrap_row(w, section);
    let supply = field(w, row, "Supplied energy", "", 170.);
    let work = field(w, row, "Mechanical work", "", 170.);
    let storage = field(w, row, "Other stored changes", "", 170.);
    let losses = field(w, row, "Energy losses", "", 220.);
    caption(
        w,
        section,
        "Optional heat storage from a measured rise at fixed heat capacity",
    );
    let row = look::wrap_row(w, section);
    let capacity = field(w, row, "Heat capacity (J/K)", "", 100.);
    let rise = field(w, row, "Temperature rise (K)", "", 100.);
    let sigma = field(w, row, "Rise uncertainty (K)", "", 100.);
    caption(
        w,
        section,
        "List loss names separated by ; on each side of the thermal transfer",
    );
    let row = look::wrap_row(w, section);
    let sent = field(w, row, "Losses sent to thermal", "", 180.);
    let received = field(w, row, "Thermal inputs received", "", 180.);
    let v = view.clone();
    look::button(w, row, "Record energy balance", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open or start a project first.");
        };
        let id = look::field_text(w, experiment);
        let fields = [
            boundary, start, end, tolerance, supply, work, storage, losses, capacity, rise, sigma,
            sent, received,
        ]
        .map(|f| look::field_text(w, f));
        let answer = record(
            &mut shared.session.borrow_mut(),
            &id,
            fields.each_ref().map(|s| s.trim()),
        );
        done(w, &v, &shared, answer);
    });
    let v = view.clone();
    look::status(w, section, "Recorded energy balance", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let Some((id, _)) = w.field_value(experiment) else {
            return Arc::from("No experiment selected.");
        };
        if id.trim().is_empty() {
            return Arc::from("Name the experiment to inspect its energy balance.");
        }
        let result = kept_of(&shared.session.borrow(), &id).and_then(|kept| {
            kept.budget
                .as_ref()
                .map_or_else(|| Ok("No energy balance recorded.".into()), report)
        });
        Arc::from(result.unwrap_or_else(|why| why))
    });
}

fn terms(text: &str) -> Result<Vec<Term>, String> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    text.split(';')
        .map(|entry| {
            let (name, values) = entry
                .split_once('=')
                .ok_or_else(|| format!("Enter {entry:?} as name=joules,uncertainty"))?;
            let (joules, sigma) = values
                .split_once(',')
                .ok_or_else(|| format!("Include the uncertainty in joules for {name}"))?;
            Ok(Term::new(
                name.trim(),
                number(joules, name)?,
                number(sigma, name)?,
            ))
        })
        .collect()
}

fn record(session: &mut Session, experiment: &str, fields: [&str; 13]) -> Result<String, String> {
    let [
        boundary,
        start,
        end,
        tolerance,
        supply,
        work,
        storage,
        losses,
        capacity,
        rise,
        sigma,
        sent,
        received,
    ] = fields;
    let mut kept = kept_of(session, experiment)?;
    let mut stored_change = terms(storage)?;
    if !capacity.is_empty() || !rise.is_empty() || !sigma.is_empty() {
        let c = number(capacity, "Heat capacity (J/K)")?;
        if c <= 0. {
            return Err("Heat capacity must be positive".into());
        }
        let delta = number(rise, "Temperature rise (K)")?;
        stored_change.push(Term::new(
            &format!("temperature rise {delta} K × {c} J/K"),
            delta * c,
            number(sigma, "Rise uncertainty (K)")? * c,
        ));
    }
    let names = |s: &str| {
        s.split(';')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let budget = Budget {
        boundary: boundary.to_owned(),
        interval_s: (number(start, "From (s)")?, number(end, "Until (s)")?),
        supplied: terms(supply)?,
        stored_change,
        work: terms(work)?,
        losses: terms(losses)?,
        into_thermal: names(sent),
        thermal_inputs: names(received),
        numerical_tolerance_j: number(tolerance, "Numerical tolerance (J)")?,
    };
    let line = report(&budget)?;
    kept.budget = Some(budget);
    keep(session, &kept, "Record energy balance")?;
    Ok(line)
}

fn report(budget: &Budget) -> Result<String, String> {
    let checked = budget.check()?;
    let (from, to) = budget.interval_s;
    let mut lines = vec![format!(
        "{} · {from}–{to} s for all terms · independent 1σ uncertainties",
        budget.boundary
    )];
    for (kind, terms) in [
        ("supplied", &budget.supplied),
        ("stored change", &budget.stored_change),
        ("work", &budget.work),
        ("loss", &budget.losses),
    ] {
        for t in terms {
            lines.push(format!(
                "{kind} {} = {} ± {} J",
                t.name, t.joules, t.uncertainty_j
            ));
        }
    }
    lines.push(checked.text());
    Ok(lines.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::Seed;

    #[test]
    fn measured_energy_counts_winding_heat_once_and_keeps_the_last_valid_balance() {
        let (mut session, _) = Session::new_project("Drive", Seed::Experiment).unwrap();
        let mut input = [
            "drive and housing",
            "2",
            "4",
            "0.001",
            "battery=10,0.01",
            "shaft=9.17,0.01",
            "",
            "winding=0.8,0.2; room=0.3,0.02",
            "2",
            "0.25",
            "0.01",
            "winding",
            "winding",
        ];
        let line = record(&mut session, "Drive", input).unwrap();
        // 10 - 9.17 - 2 × 0.25 - 0.3 = 0.03 J. The internal transfer contributes
        // neither 0.8 J nor its uncertainty. σ² = 2 × 0.01² + 2 × 0.02².
        for expected in [
            "drive and housing · 2–4 s",
            "0.5 ± 0.02 J",
            "residual 0.030000 J",
            "tolerance 0.001000 J",
            "uncertainty 0.031623 J",
            "thermal model: winding",
        ] {
            assert!(line.contains(expected), "{line}");
        }
        input[11] = "";
        assert!(
            record(&mut session, "Drive", input)
                .unwrap_err()
                .contains("counted twice")
        );
        input[11] = "missing";
        assert!(record(&mut session, "Drive", input).is_err());
        input[11] = "winding";
        input[2] = "2";
        assert!(record(&mut session, "Drive", input).is_err());
        let saved = kept_of(&session, "Drive").unwrap().budget.unwrap();
        assert_eq!(report(&saved).unwrap(), line);
    }
}
