//! Potentiometer `shaft_binding`: a mechanical shaft bound, explicitly, to a part model's fraction
//! control on the clock.
//!
//! - **Nothing moves the model until a binding exists.** Turning the cosmetic knob body (the
//!   Castle's `Shaft angle`) changes no electrical value; `Bind shaft` binds the shaft to the
//!   chosen fraction control (a knob's `position`).
//! - **The mapping is mechanical.** The synthetic knob has 270° of travel between its stops: 0° at
//!   RET is a fraction of 0 and 270° at VIN is 1, so 67.5°, 135° and 202.5° are 0.25, 0.50 and
//!   0.75. An angle beyond a stop is refused: the shaft cannot reach it.
//! - **A reversed mating is reviewed, never inverted silently.** `Reverse mating` turns the
//!   mapping around and holds every turn until `Review direction` accepts that 0° now sits at VIN.
//! - **The stops are reachable where the model is not.** The ideal track admits 1%–99%; a turn
//!   to a stop is a real shaft position whose fraction the model cannot solve. It is shown as the
//!   missing coverage, never clamped into range.

/// The synthetic knob's travel between its two mechanical stops, degrees.
pub(crate) const TRAVEL_DEG: f64 = 270.0;

/// One shaft bound to one control.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shaft {
    /// The control it turns, by name.
    pub(crate) control: String,
    pub(crate) travel_deg: f64,
    /// The mating is turned around: 0° sits at VIN.
    pub(crate) reversed: bool,
    /// A reversed direction was reviewed and accepted.
    pub(crate) reviewed: bool,
}

/// What one turn of the shaft gives.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Turned {
    /// The fraction to apply on the clock.
    Fraction(f64),
    /// The shaft reaches this angle, but the model admits no such fraction.
    Uncovered { fraction: f64, min: f64, max: f64 },
}

impl Shaft {
    pub(crate) fn bind(control: &str) -> Shaft {
        Shaft {
            control: control.to_owned(),
            travel_deg: TRAVEL_DEG,
            reversed: false,
            reviewed: true,
        }
    }

    /// The mating is turned around; until reviewed, no turn is applied.
    pub(crate) fn reverse(&mut self) {
        self.reversed = !self.reversed;
        self.reviewed = !self.reversed;
    }

    pub(crate) fn review(&mut self) {
        self.reviewed = true;
    }

    /// The fraction `degrees` commands, against the model's admitted `min`–`max`.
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
        let along = degrees / self.travel_deg;
        let fraction = if self.reversed { 1.0 - along } else { along };
        Ok(if (min..=max).contains(&fraction) {
            Turned::Fraction(fraction)
        } else {
            Turned::Uncovered { fraction, min, max }
        })
    }

    /// `Shaft`: the binding as a builder reads it.
    pub(crate) fn text(&self) -> String {
        let direction = match (self.reversed, self.reviewed) {
            (false, _) => "0° at RET is 0, ".to_owned() + &format!("{}° at VIN is 1", self.travel_deg),
            (true, true) => format!("reversed and reviewed: 0° at VIN is 1, {}° at RET is 0", self.travel_deg),
            (true, false) => "reversed, not reviewed: no turn is applied".to_owned(),
        };
        format!("bound to {} · {}° of travel · {direction}", self.control, self.travel_deg)
    }
}

/// An angle as typed: `67.5°` or `67.5 deg`.
pub(crate) fn angle(text: &str) -> Result<f64, String> {
    let text = text.trim();
    text.strip_suffix('°')
        .or_else(|| text.strip_suffix("deg"))
        .map(str::trim)
        .and_then(|n| n.parse::<f64>().ok())
        .filter(|a| a.is_finite())
        .ok_or_else(|| format!("{text:?} is not an angle: write degrees, such as 67.5°"))
}

/// What a turn the model cannot solve leaves uncovered.
pub(crate) fn uncovered(degrees: f64, fraction: f64, min: f64, max: f64) -> String {
    format!(
        "the shaft reaches {degrees}°, a fraction of {fraction}, but the ideal model admits only \
         {min}–{max}: no electrical result covers that position, and nothing was applied"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Record's table angles, a stop, a reversed mating held until reviewed, and the cosmetic
    /// angle typed without a binding refused by the parser's own words.
    #[test]
    fn the_bound_shaft_maps_the_table_and_shows_its_stops_uncovered() {
        let mut shaft = Shaft::bind("RV1 position");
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
}
