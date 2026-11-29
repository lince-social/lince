use super::*;

pub(super) fn plan(view: &mut Page, state: &DemeterCastle) {
    view.button("New plan", Operation::New);
    if let Some(plans) = state.catalog["plans"].as_array() {
        for p in plans {
            if let (Some(id), Some(name)) = (p["uid"].as_str(), p["name"].as_str()) {
                view.choice(name, Operation::Open(id.into()), state.plan.as_deref() == Some(id));
            }
        }
    }

    view.button("Refresh", Operation::Refresh);
    view.button("Open source files", Operation::Sources);
    credits(view, state);
    field(view, state, "name", "Plan name", &state.config.name);
    field(view, state, "start", "First meal date (YYYY-MM-DD)", &state.config.start);
    field(view, state, "days", "Food-planning days (1–31)", state.config.days);
    field(view, state, "currency", "Currency name or unit identity", &state.config.currency);

    view.button("Create local price/currency units", Operation::Vocabulary);
}

pub(super) fn profile(view: &mut Page, state: &DemeterCastle) {
    field(view, state, "profile-record", "Existing Profile or Ego Record ID / slug", state.config.profile_record.as_deref().unwrap_or_default());

    view.button("Load profile from Record", Operation::ProfileRecord(false));
    if let Some(record) = &state.config.profile_record {
        view.button("Open linked Record", Operation::Reference(record.clone()));
        view.button("Unlink", Operation::UnlinkProfile);
    }
    view.label("Healthy-adult references exclude pregnancy and lactation. Example measurements must be edited before use. Manual targets remain available.");

    view.choice(
        "Adult reference profile", Operation::Profile(true), state.config.profile.is_some());
    view.choice("Manual targets", Operation::Profile(false), state.config.profile.is_none());
    if let Some(profile) = &state.config.profile {
        view.choice(
            "Male reference", Operation::Group(ReferenceGroup::Male), profile.group == ReferenceGroup::Male);
        view.choice(
            "Female reference", Operation::Group(ReferenceGroup::Female), profile.group == ReferenceGroup::Female);
        view.label(format!("Selected reference: {:?}", profile.group));
        field(view, state, "age", "Age (years)", profile.age);
        field(view, state, "weight", "Body weight (kg)", profile.weight_kg);
        field(view, state, "height", "Height (cm)", profile.height_cm);
        field(view, state, "activity", "Explicit activity factor", profile.activity_factor);
        field(view, state, "energy", "Energy override (kcal/day; blank uses estimate)", number(profile.energy_override_kcal));
        if let Ok(energy) = profile.energy() {
            view.label(
                format!(
                    "Estimated daily energy: {:.0} kcal. Mifflin–St Jeor resting estimate × your activity factor.",
                    energy.to_f64()
                ),
            );
        }
    }
    if state.config.profile_record.is_some() {
        view.label("Use Save measurements to Record to update the linked profile.");
    }
    if state.config.profile.is_some() {
        view.button("Save measurements to Record", Operation::ProfileRecord(true));
    }
}

pub(super) fn requirements(view: &mut Page, state: &DemeterCastle) {
    view.button("Reset personal overrides", Operation::ResetOverrides);
    view.label("Daily nutrient bounds: blank minimum omits it; blank maximum is unlimited. Missing and trace measurements contribute zero and remain visible in results.");
    match editor::requirements(state) {
        Ok(requirements) => {
            view.bounds = requirements.clone();
            for bound in &requirements.bounds {
                view.label(
                    format!(
                        "{} — {} / day ({})",
                        bound.nutrient.replace('_', " "),
                        unit(bound.unit),
                        bound.scope
                    ),
                );
                field(view, state,
                    &format!("nutrient:{}:lower", bound.nutrient),
                    "Minimum",
                    number(bound.bounds.lower),
                );
                field(view, state,
                    &format!("nutrient:{}:upper", bound.nutrient),
                    "Maximum",
                    number(bound.bounds.upper),
                );
                view.label(&bound.source);
                if let Some(reference) = state
                    .catalog
                    .find(catalog::Rows::NutrientReferences, &bound.nutrient)
                    .and_then(|r| r["uid"].as_str())
                {
                    view.button("Reference source", Operation::Reference(reference.into()));
                }
                view.label(
                    format!(
                        "Seven-day reference total: minimum {}, maximum {} {}. Daily bounds still apply each day.",
                        bound
                            .bounds
                            .lower
                            .map(|v| format!("{:.3}", v.to_f64() * 7.0))
                            .unwrap_or_else(|| "omitted".into()),
                        bound
                            .bounds
                            .upper
                            .map(|v| format!("{:.3}", v.to_f64() * 7.0))
                            .unwrap_or_else(|| "unlimited".into()),
                        unit(bound.unit)
                    ),
                );

                view.button("Omit this target", Operation::ToggleNutrient(bound.nutrient.clone()));
            }
            for share in &requirements.energy_shares {
                view.label(
                    format!(
                        "{} — share of actual daily energy",
                        share.nutrient.replace('_', " ")
                    ),
                );
                field(view, state,
                    &format!("share:{}:lower", share.nutrient),
                    "Minimum energy share (%)",
                    format!("{:.3}", share.lower.to_f64() * 100.0),
                );
                field(view, state,
                    &format!("share:{}:upper", share.nutrient),
                    "Maximum energy share (%)",
                    format!("{:.3}", share.upper.to_f64() * 100.0),
                );

                view.button("Remove energy-share constraint", Operation::RemoveShare(share.nutrient.clone()));
            }
        }
        Err(error) => view.label(error),
    }
    for field in &state.config.disabled_nutrients {
        view.button(
            &format!("Restore {field}"),
            Operation::ToggleNutrient(field.clone()),
        );
    }
    field(view, state, "new:nutrient", "Additional measured nutrient field (for example iodine_ug)", "");
    field(view, state, "new:lower", "Additional daily minimum", "");
    field(view, state, "new:upper", "Additional daily maximum", "");

    view.button("Add personal target", Operation::AddNutrient);
    field(view, state, "volume", "Container capacity per day (mL; optional)", number(state.config.volume_ml_per_day));
    view.label("A volume limit requires measured mL per usable gram for every selected food.");
}
