//! A material grade linked to the stock a revision describes (Ailuros 06, "Link a material grade
//! to a lot, supplier evidence, composition, fabrication process, treatment, orientation,
//! environment, date and permitted uses.").
//!
//! - **Whole or refused.** [`Grade::validate`] names the first link that is missing: a grade
//!   with no lot, no supplier evidence, no composition, no process, no treatment (write `none`
//!   for untreated stock), no orientation (write `isotropic` when the stock has none), no
//!   environment, no date or no permitted use is not accepted.
//! - **Composition.** Each [`Constituent`] is a share in percent by mass (`wt%`), volume (`vol%`)
//!   or amount (`mol%`), all in one basis, each above 0 and their sum at most 100 %.
//! - **Orientation.** The stock's reference direction (a rolling, print or fibre direction) in
//!   the material's own axes, with what it is called; or explicitly isotropic.
//! - **Date.** The lot's date, `YYYY-MM-DD`, checked as a calendar date.
//! - **One revision, one lot.** The grade travels with the material revision it is linked to
//!   (`lince.material/1`, field `grade`); another lot is another revision, so whatever pinned a
//!   revision keeps the stock it was pinned to.

use serde::{Deserialize, Serialize};

use crate::Result;

/// One constituent of a grade's composition: a share in percent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Constituent {
    pub name: String,
    pub percent: f64,
    /// `wt%`, `vol%` or `mol%`.
    pub unit: String,
}

/// The units a composition may be stated in.
pub const COMPOSITION_UNITS: [&str; 3] = ["wt%", "vol%", "mol%"];

/// The stock's reference direction, or the statement that it has none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Orientation {
    /// In the material's own axes; `None` only for isotropic stock.
    pub axis: Option<[f64; 3]>,
    /// What the direction is (`rolling direction`, `print direction`), or `isotropic`.
    pub meaning: String,
}

impl Orientation {
    /// Reads `isotropic`, or `x,y,z meaning` such as `1,0,0 rolling direction`.
    pub fn parse(text: &str) -> Result<Orientation> {
        let t = text.trim();
        if t == "isotropic" {
            return Ok(Orientation {
                axis: None,
                meaning: "isotropic".into(),
            });
        }
        let (axis, meaning) = t.split_once(char::is_whitespace).ok_or_else(|| {
            format!(
                "{t:?} is no orientation: write isotropic, or x,y,z and what it is, such as \
                 1,0,0 rolling direction"
            )
        })?;
        let parts: Vec<&str> = axis.split(',').map(str::trim).collect();
        let [x, y, z] = parts.as_slice() else {
            return Err(format!("{t:?} is no orientation: the axis is x,y,z"));
        };
        let mut out = [0.; 3];
        for (slot, part) in out.iter_mut().zip([x, y, z]) {
            *slot = part
                .parse()
                .map_err(|_| format!("{t:?} is no orientation: {part:?} is no number"))?;
        }
        let o = Orientation {
            axis: Some(out),
            meaning: meaning.trim().to_owned(),
        };
        o.validate()?;
        Ok(o)
    }

    fn validate(&self) -> Result<()> {
        let meaning = self.meaning.trim();
        match self.axis {
            None if meaning == "isotropic" => Ok(()),
            None => Err(format!(
                "the orientation {meaning:?} names no axis: give x,y,z, or write isotropic"
            )),
            Some(_) if meaning == "isotropic" => {
                Err("isotropic stock has no reference axis: leave the axis out".into())
            }
            Some(_) if meaning.is_empty() => {
                Err("say what the orientation's axis is, such as rolling direction".into())
            }
            Some(a) => {
                let length = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
                if !length.is_finite() || length <= 0. {
                    return Err("the orientation needs a nonzero axis".into());
                }
                Ok(())
            }
        }
    }

    pub fn text(&self) -> String {
        match self.axis {
            None => self.meaning.clone(),
            Some([x, y, z]) => format!("{} along {x},{y},{z}", self.meaning),
        }
    }
}

/// A grade and the lot of stock it was supplied as.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grade {
    /// The grade's designation, such as `EN AW-6061`.
    pub grade: String,
    /// The lot, heat or batch the stock came from.
    pub lot: String,
    /// The supplier's evidence: certificate references, or project members under `evidence/`.
    pub supplier_evidence: Vec<String>,
    pub composition: Vec<Constituent>,
    /// How the stock was made: rolled, extruded, cast, printed by fused filament.
    pub process: String,
    /// What was done to it after: a temper, an anneal, a coating; `none` when nothing was.
    pub treatment: String,
    pub orientation: Orientation,
    /// The environment the stock was kept or conditioned in.
    pub environment: String,
    /// The lot's date, `YYYY-MM-DD`.
    pub date: String,
    /// What the stock may be used for.
    pub permitted_uses: Vec<String>,
}

impl Grade {
    /// Refuses a grade missing any of its links, naming the first.
    pub fn validate(&self) -> Result<()> {
        let blank = |s: &str| s.trim().is_empty();
        if blank(&self.grade) {
            return Err("a grade needs its designation".into());
        }
        let g = &self.grade;
        if blank(&self.lot) {
            return Err(format!("{g}: name the lot the stock came from"));
        }
        if self.supplier_evidence.is_empty() || self.supplier_evidence.iter().any(|e| blank(e)) {
            return Err(format!(
                "{g}: name the supplier's evidence (a certificate, or a member under evidence/)"
            ));
        }
        check_composition(g, &self.composition)?;
        if blank(&self.process) {
            return Err(format!("{g}: name the fabrication process"));
        }
        if blank(&self.treatment) {
            return Err(format!(
                "{g}: name the treatment, or write none for untreated stock"
            ));
        }
        self.orientation
            .validate()
            .map_err(|why| format!("{g}: {why}"))?;
        if blank(&self.environment) {
            return Err(format!(
                "{g}: name the environment the stock was kept or conditioned in"
            ));
        }
        check_date(&self.date).map_err(|why| format!("{g}: {why}"))?;
        if self.permitted_uses.is_empty() || self.permitted_uses.iter().any(|u| blank(u)) {
            return Err(format!("{g}: name at least one permitted use"));
        }
        let mut uses: Vec<&str> = self.permitted_uses.iter().map(|u| u.trim()).collect();
        uses.sort_unstable();
        if uses.windows(2).any(|p| p[0] == p[1]) {
            return Err(format!("{g}: a permitted use is named twice"));
        }
        Ok(())
    }

    /// Whether `use_` is one of the permitted uses.
    pub fn permits(&self, use_: &str) -> bool {
        self.permitted_uses.iter().any(|u| u.trim() == use_.trim())
    }

    /// The grade as a builder reads it.
    pub fn summary(&self) -> String {
        format!(
            "grade {} · lot {} · {} · {} · treatment {} · {} · {} · supplier evidence {} · \
             composition {} · permitted for {}",
            self.grade,
            self.lot,
            self.date,
            self.process,
            self.treatment,
            self.orientation.text(),
            self.environment,
            self.supplier_evidence.join(", "),
            self.composition
                .iter()
                .map(|c| format!("{} {} {}", c.name, c.percent, c.unit))
                .collect::<Vec<_>>()
                .join(", "),
            self.permitted_uses.join(", ")
        )
    }
}

/// A list as typed: entries separated by `;`, each trimmed, empty ones dropped.
pub fn list(text: &str) -> Vec<String> {
    text.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A composition as typed: `Al 97.9 wt%; Mg 1.0 wt%; Si 0.6 wt%`.
pub fn composition(text: &str) -> Result<Vec<Constituent>> {
    let mut out = Vec::new();
    for entry in list(text) {
        let parts: Vec<&str> = entry.split_whitespace().collect();
        let [name, percent, unit] = parts.as_slice() else {
            return Err(format!(
                "{entry:?} is no constituent: write a name, a share and its unit, such as \
                 Mg 1.0 wt%"
            ));
        };
        let percent: f64 = percent
            .parse()
            .map_err(|_| format!("{entry:?}: {percent:?} is no number"))?;
        out.push(Constituent {
            name: (*name).to_owned(),
            percent,
            unit: (*unit).to_owned(),
        });
    }
    Ok(out)
}

fn check_composition(grade: &str, constituents: &[Constituent]) -> Result<()> {
    let Some(first) = constituents.first() else {
        return Err(format!(
            "{grade}: state the composition, such as Al 97.9 wt%; Mg 1.0 wt%"
        ));
    };
    if !COMPOSITION_UNITS.contains(&first.unit.as_str()) {
        return Err(format!(
            "{grade}: {} is no composition unit: use wt%, vol% or mol%",
            first.unit
        ));
    }
    let mut names: Vec<&str> = Vec::new();
    let mut sum = 0.;
    for c in constituents {
        if c.name.trim().is_empty() {
            return Err(format!("{grade}: a constituent has no name"));
        }
        if c.unit != first.unit {
            return Err(format!(
                "{grade}: {} is in {} and {} in {}: state the whole composition in one unit",
                first.name, first.unit, c.name, c.unit
            ));
        }
        if !(c.percent.is_finite() && c.percent > 0. && c.percent <= 100.) {
            return Err(format!(
                "{grade}: {} {} {} is not a share above 0 and up to 100",
                c.name, c.percent, c.unit
            ));
        }
        if names.contains(&c.name.trim()) {
            return Err(format!("{grade}: {} is named twice", c.name));
        }
        names.push(c.name.trim());
        sum += c.percent;
    }
    // The shares as entered may round; more than a hundredth of a percent over is an error.
    if sum > 100. + 1e-2 {
        return Err(format!(
            "{grade}: the composition adds up to {sum} {}, above 100",
            first.unit
        ));
    }
    Ok(())
}

/// Refuses anything but a calendar date written `YYYY-MM-DD`.
pub fn check_date(text: &str) -> Result<()> {
    let refuse = || format!("{text:?} is no date: write YYYY-MM-DD, such as 2026-12-01");
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return Err(refuse());
    }
    let number = |range: std::ops::Range<usize>| -> Result<u32> {
        let part = &text[range];
        if !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(refuse());
        }
        part.parse().map_err(|_| refuse())
    };
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Err(refuse()),
    };
    if day == 0 || day > days {
        return Err(refuse());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet() -> Grade {
        Grade {
            grade: "EN AW-6061".into(),
            lot: "H-2291".into(),
            supplier_evidence: vec!["mill certificate MC-4471".into()],
            composition: composition("Al 97.9 wt%; Mg 1.0 wt%; Si 0.6 wt%; Cu 0.25 wt%")
                .expect("a composition"),
            process: "rolled sheet".into(),
            treatment: "T6".into(),
            orientation: Orientation::parse("1,0,0 rolling direction").expect("an orientation"),
            environment: "dry store, 20 °C".into(),
            date: "2026-11-30".into(),
            permitted_uses: list("bracket; enclosure"),
        }
    }

    #[test]
    fn a_grade_names_every_link_it_lacks() {
        let whole = sheet();
        assert_eq!(whole.validate(), Ok(()));
        assert!(whole.permits("bracket") && !whole.permits("pressure vessel"));
        let refused = |g: Grade, says: &str| {
            let why = g.validate().expect_err("refused");
            assert!(why.contains(says), "{why} should say {says}");
        };
        refused(Grade { lot: " ".into(), ..sheet() }, "lot");
        refused(Grade { supplier_evidence: vec![], ..sheet() }, "supplier's evidence");
        refused(Grade { composition: vec![], ..sheet() }, "composition");
        refused(Grade { process: String::new(), ..sheet() }, "fabrication process");
        refused(Grade { treatment: String::new(), ..sheet() }, "treatment");
        refused(Grade { environment: String::new(), ..sheet() }, "environment");
        refused(Grade { date: "2026-02-30".into(), ..sheet() }, "no date");
        refused(Grade { date: "30.11.2026".into(), ..sheet() }, "no date");
        refused(Grade { permitted_uses: vec![], ..sheet() }, "permitted use");
        refused(Grade { permitted_uses: list("bracket; bracket"), ..sheet() }, "twice");
        // 2024 is a leap year; 2100 is not.
        assert_eq!(check_date("2024-02-29"), Ok(()));
        assert!(check_date("2100-02-29").is_err());
    }

    #[test]
    fn a_composition_is_shares_in_one_unit_up_to_a_hundred() {
        let over = composition("Al 98 wt%; Mg 3 wt%").expect("reads");
        let why = check_composition("g", &over).expect_err("101 %");
        assert!(why.contains("above 100"), "{why}");
        let mixed = composition("Al 98 wt%; Mg 1 vol%").expect("reads");
        assert!(check_composition("g", &mixed).expect_err("mixed").contains("one unit"));
        let unknown = composition("Al 98 ppm").expect("reads");
        assert!(check_composition("g", &unknown).expect_err("ppm").contains("wt%"));
        assert!(composition("Al ninety wt%").is_err());
        // 97.9 + 1.0 + 0.6 + 0.25 = 99.75 %: the rest unstated, which is allowed.
        assert_eq!(check_composition("g", &sheet().composition), Ok(()));
    }

    #[test]
    fn an_orientation_is_an_axis_with_its_name_or_isotropic() {
        assert_eq!(
            Orientation::parse("isotropic"),
            Ok(Orientation {
                axis: None,
                meaning: "isotropic".into()
            })
        );
        let rolled = Orientation::parse("0,0,2 print direction").expect("an axis");
        assert_eq!(rolled.axis, Some([0., 0., 2.]));
        assert_eq!(rolled.text(), "print direction along 0,0,2");
        assert!(Orientation::parse("0,0,0 rolling direction").is_err());
        assert!(Orientation::parse("rolled").is_err());
        assert!(
            Orientation {
                axis: Some([1., 0., 0.]),
                meaning: "isotropic".into()
            }
            .validate()
            .is_err()
        );
    }
}
