//! Marginal travel work for a carried collector, at the same battery bus
//! as the original duty. Downhill potential is never a second brake credit.
use super::*;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Collector {
    pub size: [f64; 3], // installed mass, projected area, price
    pub currency: String,
    pub model: [f64; 4], // rolling coefficient, Cd, air density, conversion efficiency
    pub route: String,
}
impl Collector {
    pub fn apply(&self, day: &mut Day, source: &str) -> Result<String, String> {
        let [kg, area, amount] = self.size;
        let [rr, cd, rho, eff] = self.model;
        campaign::label("currency", &self.currency)?;
        if !self.size.into_iter().all(|x| (0.0..=1e9).contains(&x))
            || ![rr, cd, rho].into_iter().all(|x| (0.0..=1e4).contains(&x))
            || !(1e-6..=1.).contains(&eff)
        {
            return Err("Use nonnegative mass, area, cost, rolling coefficient, drag and air density, with drive efficiency in (0, 1].".into());
        }
        let line = format!(
            "Collector {source} · {kg} kg · {area} m² · {amount} {}",
            self.currency
        );
        if self.route == "stationary" {
            return Ok(format!("{line} · remains at dock, 0 Wh added travel"));
        }
        let mut travel = day
            .loads
            .iter()
            .filter_map(|u| (u.task == Task::Travel).then_some(u.span))
            .collect::<Vec<_>>();
        travel.sort_by(|a, b| a.from.total_cmp(&b.from));
        let mut routes = Vec::new();
        for [a, b, dist, rise] in rows(&self.route)? {
            let span = span(a, b)?;
            let dist = forms::positive(dist)?;
            let rise = forms::number(rise)?;
            if !span.valid(day.seconds) || rise.abs() > dist {
                return Err(
                    "Use measured path length at least as large as the elevation change.".into(),
                );
            }
            routes.push((span, dist, rise));
        }
        routes.sort_by(|a, b| a.0.from.total_cmp(&b.0.from));
        if routes.windows(2).any(|p| p[0].0.overlaps(p[1].0))
            || merge(&travel) != merge(&routes.iter().map(|r| r.0).collect::<Vec<_>>())
        {
            return Err("Cover all and only the travel times with separate route segments. Include the distance and change in height for each.".into());
        }
        let mut total = 0.;
        for (span, metres, rise) in routes {
            let horizontal = ((metres - rise) * (metres + rise)).sqrt();
            let speed = metres / span.seconds();
            let rolling = rr * kg * 9.80665 * horizontal;
            let climb = kg * 9.80665 * rise.max(0.);
            let drag = 0.5 * rho * cd * area * speed.powi(2) * metres;
            let bus_j = (rolling + climb + drag) / eff;
            total += bus_j / 3600.;
            day.loads.push(Draw {
                span,
                unit: format!("collector · {source}"),
                task: Task::Travel,
                watts: bus_j / span.seconds(),
                origin: "extra rolling, climb and drag at segment mean speed".into(),
            });
        }
        day.validate()?;
        Ok(format!(
            "{line} · {total:.6} Wh added travel at segment mean speeds · excludes acceleration and any additional braking recovery"
        ))
    }
}
fn merge(v: &[Span]) -> Vec<Span> {
    let mut union: Vec<Span> = vec![];
    for &s in v {
        if let Some(last) = union.last_mut()
            && s.from <= last.until
        {
            last.until = last.until.max(s.until)
        } else {
            union.push(s)
        }
    }
    union
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlapping_motors_count_the_same_trip_once() {
        assert_eq!(
            merge(&[
                Span::new(1., 2.),
                Span::new(1., 3.),
                Span::new(3., 5.),
                Span::new(6., 7.)
            ]),
            [Span::new(1., 5.), Span::new(6., 7.)]
        );
    }
}
