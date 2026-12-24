pub(crate) const TRAVEL_DEG: f64 = 270.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shaft {
    pub(crate) control: String,
    pub(crate) owner: String,
    pub(crate) travel_deg: f64,
    pub(crate) reversed: bool,
    pub(crate) reviewed: bool,
    pub(crate) taper: Option<Taper>,
}

pub(crate) const UNVERIFIED: &str =
    "contact noise, wear, power capability and self-heating unverified: no model or evidence";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Taper {
    pub(crate) part: String,
    pub(crate) travel_deg: f64,
    pub(crate) points: Vec<(f64, f64)>,
}

impl Taper {
    pub(crate) fn parse(part: &str, travel_deg: f64, text: &str) -> Result<Taper, String> {
        if part.trim().is_empty() {
            return Err("a measured taper names the identified part it was measured on".into());
        }
        if !(travel_deg.is_finite() && travel_deg > 0.0) {
            return Err(format!("{travel_deg}° is no measured travel"));
        }
        let points = text
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|pair| {
                let (a, f) = pair
                    .split_once(':')
                    .ok_or_else(|| format!("{pair:?}: write angle:fraction, such as 135:0.42"))?;
                let a = angle(&format!("{}°", a.trim().trim_end_matches('°')))?;
                let f: f64 = f
                    .trim()
                    .parse()
                    .map_err(|_| format!("{pair:?}: {f:?} is no fraction"))?;
                Ok((a, f))
            })
            .collect::<Result<Vec<_>, String>>()?;
        if points.len() < 2 {
            return Err("a measured taper needs at least two points".into());
        }
        if points.windows(2).any(|p| p[1].0 <= p[0].0 || p[1].1 < p[0].1) {
            return Err("taper angles must increase and fractions never decrease".into());
        }
        if points
            .iter()
            .any(|(a, f)| !(0.0..=travel_deg).contains(a) || !(0.0..=1.0).contains(f))
        {
            return Err(format!(
                "every taper point lies within 0–{travel_deg}° and a fraction of 0–1"
            ));
        }
        Ok(Taper {
            part: part.trim().to_owned(),
            travel_deg,
            points,
        })
    }

    fn inverse(&self, fraction:f64) -> Option<f64> {
        let mut answer=None;
        for pair in self.points.windows(2) {
            let ((a,x),(b,y))=(pair[0],pair[1]);
            if !(x..=y).contains(&fraction){continue;}
            if x==y {return None;}
            let angle=a+(b-a)*((fraction-x)/(y-x));
            if answer.is_some_and(|prev:f64|(prev-angle).abs()>1e-9) {return None;}
            answer=Some(angle);
        }
        answer
    }

    pub(crate) fn fraction(&self, degrees: f64) -> Option<f64> {
        self.points.windows(2).find_map(|p| {
            let ((a0, f0), (a1, f1)) = (p[0], p[1]);
            (a0..=a1)
                .contains(&degrees)
                .then(|| f0 + (f1 - f0) * (degrees - a0) / (a1 - a0))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Observation {
    pub(crate) degrees: f64,
    pub(crate) load_ohms: Option<f64>,
    pub(crate) volts: f64,
}

pub(crate) fn predicted(fraction: f64, track_ohms: f64, supply_v: f64, load: Option<f64>) -> f64 {
    let a = (1.0 - fraction) * track_ohms;
    let b = fraction * track_ohms;
    let d = load.map_or(b, |l| b * l / (b + l));
    supply_v / (a + d) * d
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HeldOut {
    pub(crate) count: usize,
    pub(crate) worst_v: f64,
    pub(crate) passed: bool,
}


#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Turned {
    Fraction(f64),
    Uncovered { fraction: f64, min: f64, max: f64 },
}

impl Shaft {
    pub(crate) fn bind(control: &str, owner: &str) -> Shaft {
        Shaft {
            control: control.to_owned(),
            owner: owner.to_owned(),
            travel_deg: TRAVEL_DEG,
            reversed: false,
            reviewed: true,
            taper: None,
        }
    }

    pub(crate) fn measure(&mut self, taper: Taper) {
        self.travel_deg = taper.travel_deg;
        self.taper = Some(taper);
        if self.reversed {
            self.reviewed = false;
        }
    }

    pub(crate) fn compare(
        &self,
        observations: &[Observation],
        track_ohms: f64,
        supply_v: f64,
        tolerance_v: f64,
    ) -> Result<HeldOut, String> {
        let taper = self
            .taper
            .as_ref()
            .ok_or("no measured taper: press Use measured taper first")?;
        if observations.is_empty() {
            return Err("no held-out observation to compare".into());
        }
        let mut worst_v = 0.0_f64;
        for o in observations {
            if taper.points.iter().any(|(a, _)| *a == o.degrees) {
                return Err(format!(
                    "{}° is a taper point: an observation used to fit cannot validate it",
                    o.degrees
                ));
            }
            let fraction = taper.fraction(o.degrees).ok_or_else(|| {
                format!("{}° lies beyond the measured points: its endpoint behaviour is unmeasured", o.degrees)
            })?;
            worst_v = worst_v.max((predicted(fraction, track_ohms, supply_v, o.load_ohms) - o.volts).abs());
        }
        Ok(HeldOut {
            count: observations.len(),
            worst_v,
            passed: worst_v <= tolerance_v,
        })
    }

    pub(crate) fn reverse(&mut self) {
        self.reversed = !self.reversed;
        self.reviewed = !self.reversed;
    }

    pub(crate) fn review(&mut self) {
        self.reviewed = true;
    }

    pub(super) fn angle_of(&self,fraction:f64)->Option<f64>{
        if !self.reviewed || !(0.0..=1.).contains(&fraction) {return None;}
        let a=match &self.taper {
            Some(t)=>t.inverse(fraction)?,
            None=>self.travel_deg*fraction,
        };
        Some(if self.reversed {self.travel_deg-a} else {a})
    }

    pub(crate) fn turn(&self, degrees: f64, min: f64, max: f64) -> Result<Turned, String> {
        if !self.reviewed {
            return Err(format!(
                "the shaft's mating on {} is reversed: press Review direction to accept that 0° \
                 now sits at VIN before turning it",
                self.control
            ));
        }
        if !(degrees.is_finite() && (0.0..=self.travel_deg).contains(&degrees)) {
            return Err(format!(
                "{degrees}° is beyond the shaft's stops at 0° and {}°",
                self.travel_deg
            ));
        }
        let from_ret = if self.reversed {
            self.travel_deg - degrees
        } else {
            degrees
        };
        let fraction = match &self.taper {
            None => from_ret / self.travel_deg,
            Some(taper) => taper.fraction(from_ret).ok_or_else(|| {
                format!(
                    "{degrees}° is a real shaft position beyond the points measured on {}: its \
                     endpoint behaviour is unmeasured, and nothing was applied",
                    taper.part
                )
            })?,
        };
        Ok(if (min..=max).contains(&fraction) {
            Turned::Fraction(fraction)
        } else {
            Turned::Uncovered { fraction, min, max }
        })
    }

    pub(crate) fn text(&self) -> String {
        let direction = match (self.reversed, self.reviewed) {
            (false, _) => "0° at RET is 0, ".to_owned() + &format!("{}° at VIN is 1", self.travel_deg),
            (true, true) => format!("reversed and reviewed: 0° at VIN is 1, {}° at RET is 0", self.travel_deg),
            (true, false) => "reversed, not reviewed: no turn is applied".to_owned(),
        };
        let source = match &self.taper {
            None => "a synthetic linear track".to_owned(),
            Some(t) => format!(
                "the taper measured on {} at {} point(s) · {UNVERIFIED}",
                t.part,
                t.points.len()
            ),
        };
        format!(
            "bound to {} · {}° of travel · {direction} · {source}",
            self.control, self.travel_deg
        )
    }
}

pub(crate) fn observations(text: &str) -> Result<Vec<Observation>, String> {
    text.split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|item| {
            let parts: Vec<&str> = item.split(':').map(str::trim).collect();
            let [a, load, v] = parts[..] else {
                return Err(format!("{item:?}: write angle:load:volts, such as 135:10000:2"));
            };
            let degrees = angle(&format!("{}°", a.trim_end_matches('°')))?;
            let load_ohms = match load {
                "ideal" => None,
                l => Some(
                    l.parse::<f64>()
                        .ok()
                        .filter(|x| x.is_finite() && *x > 0.0)
                        .ok_or_else(|| format!("{item:?}: {l:?} is no load in ohms"))?,
                ),
            };
            let volts = v
                .trim_end_matches('V')
                .trim()
                .parse::<f64>()
                .map_err(|_| format!("{item:?}: {v:?} is no reading in volts"))?;
            Ok(Observation {
                degrees,
                load_ohms,
                volts,
            })
        })
        .collect()
}

pub(crate) fn angle(text: &str) -> Result<f64, String> {
    let text = text.trim();
    text.strip_suffix('°')
        .or_else(|| text.strip_suffix("deg"))
        .map(str::trim)
        .and_then(|n| n.parse::<f64>().ok())
        .filter(|a| a.is_finite())
        .ok_or_else(|| format!("{text:?} is not an angle: write degrees, such as 67.5°"))
}

pub(crate) fn uncovered(degrees: f64, fraction: f64, min: f64, max: f64) -> String {
    format!(
        "the shaft reaches {degrees}°, a fraction of {fraction}, but the ideal model admits only \
         {min}–{max}: no electrical result covers that position, and nothing was applied"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bound_shaft_maps_the_table_and_shows_its_stops_uncovered() {
        let mut shaft = Shaft::bind("RV1 position", "track-1");
        for (degrees, fraction) in [(67.5, 0.25), (135.0, 0.5), (202.5, 0.75)] {
            assert_eq!(shaft.turn(degrees, 0.01, 0.99), Ok(Turned::Fraction(fraction)));
        }
        assert_eq!(
            shaft.turn(0.0, 0.01, 0.99),
            Ok(Turned::Uncovered { fraction: 0.0, min: 0.01, max: 0.99 })
        );
        assert_eq!(
            shaft.turn(270.0, 0.01, 0.99),
            Ok(Turned::Uncovered { fraction: 1.0, min: 0.01, max: 0.99 })
        );
        assert!(shaft.turn(271.0, 0.01, 0.99).unwrap_err().contains("beyond the shaft's stops"));
        shaft.reverse();
        assert!(shaft.turn(67.5, 0.01, 0.99).unwrap_err().contains("Review direction"));
        assert!(shaft.text().contains("not reviewed"));
        shaft.review();
        assert_eq!(shaft.turn(67.5, 0.01, 0.99), Ok(Turned::Fraction(0.75)));
        assert_eq!(angle("202.5°"), Ok(202.5));
        assert_eq!(angle("90 deg"), Ok(90.0));
        assert!(angle("90").is_err());
    }

    #[test]
    fn a_measured_taper_replaces_the_virtual_control_and_is_checked_on_held_out_readings() {
        let mut shaft = Shaft::bind("RV1 position", "track-1");
        let taper = Taper::parse("RV1 serial 0042", 280.0, "5:0.02, 140:0.5, 275:0.98").unwrap();
        shaft.measure(taper);
        assert_eq!(shaft.travel_deg, 280.0);
        assert!(shaft.text().contains("RV1 serial 0042") && shaft.text().contains("self-heating"));
        assert_eq!(shaft.turn(140.0, 0.01, 0.99), Ok(Turned::Fraction(0.5)));
        let between = match shaft.turn(72.5, 0.01, 0.99).unwrap() {
            Turned::Fraction(f) => f,
            other => panic!("{other:?}"),
        };
        assert!((between - 0.26).abs() < 1e-12, "{between}");
        assert!(shaft.turn(2.0, 0.01, 0.99).unwrap_err().contains("unmeasured"));
        assert!(shaft.turn(281.0, 0.01, 0.99).unwrap_err().contains("stops"));
        shaft.reverse();
        assert!(shaft.turn(140.0, 0.01, 0.99).is_err(), "a reversed mating is reviewed first");
        shaft.review();
        assert_eq!(shaft.turn(140.0, 0.01, 0.99), Ok(Turned::Fraction(0.5)));
        shaft.reverse();
        shaft.review();

        let p = |deg: f64| shaft.taper.as_ref().unwrap().fraction(deg).unwrap();
        let reading = |deg: f64, load: Option<f64>| predicted(p(deg), 10_000.0, 5.0, load);
        assert!((predicted(0.5, 10_000.0, 5.0, Some(10_000.0)) - 2.0).abs() < 1e-12);
        let held = observations(&format!(
            "72.5:ideal:{:.6}, 200:10000:{:.6}",
            reading(72.5, None),
            reading(200.0, Some(10_000.0)) + 0.0004
        ))
        .unwrap();
        let fine = shaft.compare(&held, 10_000.0, 5.0, 1e-3).unwrap();
        assert!(fine.passed && fine.count == 2 && fine.worst_v > 3e-4, "{fine:?}");
        let off = observations("200:10000:2.9").unwrap();
        assert!(!shaft.compare(&off, 10_000.0, 5.0, 1e-3).unwrap().passed);
        let fitted = observations("140:ideal:2.5").unwrap();
        assert!(shaft.compare(&fitted, 10_000.0, 5.0, 1e-3).unwrap_err().contains("taper point"));
        assert!(Taper::parse("", 280.0, "0:0, 280:1").is_err());
        assert!(Taper::parse("RV1", 280.0, "0:0.5, 280:0.4").is_err());
    }
}
