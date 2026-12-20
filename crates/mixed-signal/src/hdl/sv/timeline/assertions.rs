use super::*;
enum Rule {
    Expect(u64, Word),
    Pulse(u64),
    Setup(usize, u64),
    Hold(usize, u64, Option<u64>),
    Known(usize),
}
pub(super) struct Monitor {
    id: usize,
    rule: Rule,
    seen: usize,
    description: String,
}
impl Monitor {
    pub(super) fn parse(d: &Design, s: &str, events: &mut Events) -> Result<Vec<Self>, String> {
        let mut monitors = vec![];
        let clock = |name: &str| -> Result<usize, String> {
            let id = d.id(name)?;
            if d.signals[id].width != 1 {
                return Err(format!("{name} must be scalar."));
            }
            Ok(id)
        };
        for words in lines(s) {
            let (id, rule) = match words.as_slice() {
                ["expect", t, name, value] => {
                    let id = d.id(name)?;
                    let t = ns(t)?;
                    events.entry(t).or_default();
                    (id, Rule::Expect(t, literal(&d.signals[id], value)?))
                }
                ["pulse", name, width] => (clock(name)?, Rule::Pulse(ns(width)?)),
                ["known", name, clk] => (d.id(name)?, Rule::Known(clock(clk)?)),
                ["setup", name, clk, width] => (d.id(name)?, Rule::Setup(clock(clk)?, ns(width)?)),
                ["hold", name, clk, width] => {
                    (d.id(name)?, Rule::Hold(clock(clk)?, ns(width)?, None))
                }
                _ => return Err(format!("Unknown timing assertion · {}", words.join(" "))),
            };
            if monitors.len() >= 256 {
                return Err("Use at most 256 timing assertions.".into());
            }
            monitors.push(Monitor {
                id,
                rule,
                seen: 0,
                description: words.join(" "),
            })
        }
        Ok(monitors)
    }
    pub(super) fn inspect(
        &mut self,
        d: &Design,
        before: &[Word],
        last: &[u64],
        time: u64,
        report: &mut Trace,
    ) {
        let i = self.id;
        let value = d.values[i];
        let changed = before[i] != value;
        let rising = |id: usize| before[id].number() == Some(0) && d.values[id].number() == Some(1);
        let failure = match &mut self.rule {
            Rule::Expect(t, w) if time == *t => {
                (value != *w).then(|| format!("expected {}, got {}", w.text(), value.text()))
            }
            Rule::Known(clk) if rising(*clk) => value
                .number()
                .is_none()
                .then(|| format!("observed {}", value.text())),
            Rule::Pulse(width) if time != 0 && changed => {
                let elapsed = time - last[i];
                if before[i].number().is_none() || value.number().is_none() {
                    Some("unknown clock level".into())
                } else {
                    (elapsed < *width).then(|| format!("pulse lasted {elapsed} ns"))
                }
            }
            Rule::Setup(clk, width) if rising(*clk) => {
                let stable = if changed { 0 } else { time - last[i] };
                if value.number().is_none() {
                    Some("data was unknown".into())
                } else {
                    (stable < *width).then(|| format!("stable for {stable} ns"))
                }
            }
            Rule::Hold(clk, width, edge) => {
                let sample = rising(*clk);
                if sample {
                    *edge = Some(time)
                }
                let Some(start) = *edge else { return };
                if !sample && !changed {
                    return;
                }
                let elapsed = time - start;
                if sample && value.number().is_none() {
                    Some("data was unknown".into())
                } else if changed && elapsed < *width {
                    Some(format!("changed {elapsed} ns after sample"))
                } else if sample {
                    None
                } else {
                    return;
                }
            }
            _ => return,
        };
        self.seen += 1;
        report.assertions += 1;
        if let Some(reason) = failure {
            report.fail(
                time,
                &d.signals[i],
                format!("{} · {reason}", self.description),
            )
        }
    }
    pub(super) fn finish(self, d: &Design, until: u64, report: &mut Trace) {
        if self.seen == 0 {
            report.fail(
                until,
                &d.signals[self.id],
                format!("{} · no sample edge", self.description),
            );
        } else if let Rule::Hold(_, width, Some(t)) = self.rule
            && until - t < width
        {
            report.fail(
                until,
                &d.signals[self.id],
                format!("{} · capture ends inside the hold window", self.description),
            );
        }
    }
}
