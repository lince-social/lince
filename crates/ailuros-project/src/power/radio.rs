//! Measured over-the-air trials. One transmitted packet carries one sample.
//! Each record reports an entire station interval, including energy spent on
//! failed transmissions. A complete dropout has no delivered sample cost.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
pub const CONDITIONS: [&str; 4] = [
    "Exposed idle",
    "Exposed running",
    "Closed idle",
    "Closed running",
];
pub const METRICS: [&str; 4] = ["dBm", "loss %", "delay ms", "mJ/delivered sample"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Station {
    pub name: String,
    pub xyz_m: [f64; 3],
    pub heading_deg: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    /// Received signal strength, mean of successfully received packets.
    pub dbm: Option<f64>,
    pub sent: u32,
    pub delivered: u32,
    pub mean_delay_ms: Option<f64>,
    pub joules: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Campaign {
    pub trial: String,
    /// Source record and instrument setting, site datum and drive program.
    pub protocol: String,
    pub sample_bytes: u32,
    pub interval_ms: f64,
    pub stations: Vec<Station>,
    pub samples: [BTreeMap<String, Observation>; 4],
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub station: Station,
    pub distance_m: f64,
    pub measured: [[Option<f64>; 4]; 4],
}
fn distance(a: &Station, b: &Station) -> f64 {
    (0..3)
        .map(|i| (a.xyz_m[i] - b.xyz_m[i]).powi(2))
        .sum::<f64>()
        .sqrt()
}
impl Observation {
    pub fn measures(&self) -> Result<[Option<f64>; 4], String> {
        if self.sent == 0
            || self.delivered > self.sent
            || !self.joules.is_finite()
            || self.joules < 0.
            || self.joules > 1e12
        {
            return Err("Require a positive sent count, 0 to sent deliveries and metered nonnegative joules".into());
        }
        if self
            .dbm
            .is_some_and(|x| !x.is_finite() || !(-300.0..=150.).contains(&x))
            || self
                .mean_delay_ms
                .is_some_and(|x| !x.is_finite() || x < 0. || x > 1e12)
        {
            return Err("Review received power in dBm and nonnegative delay in ms".into());
        }
        if self.delivered == 0 && (self.dbm.is_some() || self.mean_delay_ms.is_some()) {
            return Err("No sample arrived. Leave received packet level and delay unknown.".into());
        }
        Ok([
            self.dbm,
            Some(100. * f64::from(self.sent - self.delivered) / f64::from(self.sent)),
            self.mean_delay_ms,
            (self.delivered != 0).then(|| 1000. * self.joules / f64::from(self.delivered)),
        ])
    }
}
impl Campaign {
    pub fn map(&self) -> Result<Vec<Row>, String> {
        if self.trial.trim().is_empty()
            || self.protocol.trim().is_empty()
            || self.sample_bytes == 0
            || !self.interval_ms.is_finite()
            || self.interval_ms <= 0.
        {
            return Err("Identify the trial, instrument, route datum and drive program. Give positive sample bytes and sampling period.".into());
        }
        if !(2..=128).contains(&self.stations.len()) {
            return Err("Give 2 to 128 ordered stations with x, y, z and heading".into());
        }
        let mut ids = BTreeSet::new();
        let mut length = 0.;
        let mut out = vec![];
        for (i, p) in self.stations.iter().enumerate() {
            if p.name.is_empty()
                || p.name.len() > 80
                || !ids.insert(&p.name)
                || p.xyz_m.iter().any(|v| !v.is_finite() || v.abs() > 1e7)
                || !(0.0..360.).contains(&p.heading_deg)
            {
                return Err(format!(
                    "Use a unique station name, finite metre coordinates and heading in [0,360) at {:?}",
                    p.name
                ));
            }
            if i > 0 {
                length += distance(&self.stations[i - 1], p)
            }
            let mut row = Row {
                station: p.clone(),
                distance_m: length,
                measured: [[None; 4]; 4],
            };
            for (condition, series) in self.samples.iter().enumerate() {
                let state = CONDITIONS[condition];
                if series.len() != self.stations.len() {
                    return Err(format!("{state} must cover the same route exactly once"));
                }
                let sample = series
                    .get(&p.name)
                    .ok_or_else(|| format!("Missing {state} at {}", p.name))?;
                row.measured[condition] = sample
                    .measures()
                    .map_err(|why| format!("{} · {state} · {why}", p.name))?;
            }
            out.push(row);
        }
        if length == 0. {
            return Err("The route needs at least two distinct positions".into());
        }
        Ok(out)
    }
}
impl Row {
    /// Effect of closing the housing while idle and running, then effect of
    /// starting the drives in each housing state. Comparisons stay paired.
    pub fn differences(&self) -> [[Option<f64>; 4]; 4] {
        [(2, 0), (3, 1), (1, 0), (3, 2)].map(|(a, b)| {
            [0, 1, 2, 3].map(|i| {
                self.measured[a][i]
                    .zip(self.measured[b][i])
                    .map(|(u, v)| u - v)
            })
        })
    }
    pub fn summary(&self) -> String {
        let p = &self.station;
        let mut lines = vec![format!(
            "{} · {:.3} m along route · {:?} m · {}°",
            p.name, self.distance_m, p.xyz_m, p.heading_deg
        )];
        let text = |values: [Option<f64>; 4], delta: bool| {
            values
                .into_iter()
                .enumerate()
                .map(|(i, v)| {
                    let unit = if delta && i == 0 {
                        "dB"
                    } else if delta && i == 1 {
                        "percentage points"
                    } else {
                        METRICS[i]
                    };
                    v.map(|v| format!("{v:+.3} {unit}"))
                        .unwrap_or_else(|| format!("{unit} unknown"))
                })
                .collect::<Vec<_>>()
                .join(" · ")
        };
        for (state, values) in CONDITIONS.into_iter().zip(self.measured) {
            lines.push(format!("{state} · {}", text(values, false)));
        }
        for (change, values) in [
            "Housing at rest",
            "Housing running",
            "Drives exposed",
            "Drives closed",
        ]
        .into_iter()
        .zip(self.differences())
        {
            lines.push(format!("Δ {change} · {}", text(values, true)));
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_loss_and_energy_count_all_attempts() {
        let stations =
            [("start", [0., 0., 1.]), ("end", [3., 4., 1.])].map(|(name, xyz_m)| Station {
                name: name.into(),
                xyz_m,
                heading_deg: 90.,
            });
        let sample = |dbm, delivered| Observation {
            dbm: Some(dbm),
            sent: 100,
            delivered,
            mean_delay_ms: Some(2.),
            joules: 0.5,
        };
        let mut trial = Campaign {
            trial: "day1".into(),
            protocol: "station rig".into(),
            sample_bytes: 50,
            interval_ms: 50.,
            stations: stations.into(),
            samples: [(-40., 100), (-42., 90), (-50., 80), (-55., 50)].map(|(v, d)| {
                [("start".into(), sample(v, d)), ("end".into(), sample(v, d))].into()
            }),
        };
        let b = trial.map().unwrap().pop().unwrap();
        assert_eq!(b.distance_m, 5.);
        assert_eq!(b.measured[3], [Some(-55.), Some(50.), Some(2.), Some(10.)]);
        assert_eq!(
            b.differences()[0],
            [Some(-10.), Some(20.), Some(0.), Some(1.25)]
        );
        assert_eq!(b.differences()[3][0], Some(-5.));
        trial.samples[3].insert(
            "end".into(),
            Observation {
                sent: 100,
                delivered: 0,
                dbm: None,
                mean_delay_ms: None,
                joules: 0.5,
            },
        );
        let outage = trial.map().unwrap().pop().unwrap();
        assert_eq!(outage.measured[3], [None, Some(100.), None, None]);
        assert_eq!(outage.differences()[1][3], None);
        trial.samples[0].remove("end");
        assert!(trial.map().is_err());
    }
}
