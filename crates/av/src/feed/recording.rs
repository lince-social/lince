use super::observation::{
    self, Capture, Observation, Origin, ReplayConsumer, Requirement, SensorRef, Validity, Verdict,
};

pub const HEADER: [&str; 5] = ["unit", "session", "sequence", "capture_ms", "receive_ms"];

pub const MAX_ROWS: usize = 100_000;

const MS: u64 = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub line: usize,
    pub unit: String,
    pub session: u32,
    pub sequence: u64,
    pub capture_ms: u64,
    pub receive_ms: u64,
    pub expected: Option<String>,
}

impl Row {
    pub fn age_ms(&self) -> Option<u64> {
        self.receive_ms.checked_sub(self.capture_ms)
    }
}

pub fn parse(text: &str) -> Result<Vec<Row>, String> {
    let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
    let Some((_, header)) = lines.next() else {
        return Err("The recording is empty: it needs the header unit,session,sequence,\
                    capture_ms,receive_ms and at least one row"
            .into());
    };
    let header: Vec<&str> = header.split(',').map(str::trim).collect();
    let with_expected = match header.as_slice() {
        [a, b, c, d, e] if [*a, *b, *c, *d, *e] == HEADER => false,
        [a, b, c, d, e, "expected"] if [*a, *b, *c, *d, *e] == HEADER => true,
        _ => {
            return Err(format!(
                "The recording's header is {:?}; a recording starts with \
                 unit,session,sequence,capture_ms,receive_ms and may add expected",
                header.join(",")
            ));
        }
    };
    let mut rows = Vec::new();
    for (index, raw) in lines {
        let line = index + 1;
        if rows.len() == MAX_ROWS {
            return Err(format!(
                "The recording holds more than {MAX_ROWS} rows; split it before replaying it"
            ));
        }
        let fields: Vec<&str> = raw.split(',').map(str::trim).collect();
        let wanted = if with_expected { 6 } else { 5 };
        if fields.len() != wanted {
            return Err(format!(
                "Line {line} has {} field(s), and the header names {wanted}",
                fields.len()
            ));
        }
        let whole = |name: &str, text: &str| -> Result<u64, String> {
            text.parse::<u64>().map_err(|_| {
                format!("Line {line}: {name} is {text:?}, not a whole number of the recording's unit")
            })
        };
        if fields[0].is_empty() {
            return Err(format!("Line {line} names no unit"));
        }
        let session = u32::try_from(whole("session", fields[1])?)
            .map_err(|_| format!("Line {line}: session {} is out of range", fields[1]))?;
        if session == 0 {
            return Err(format!("Line {line}: sessions are counted from 1"));
        }
        let row = Row {
            line,
            unit: fields[0].to_owned(),
            session,
            sequence: whole("sequence", fields[2])?,
            capture_ms: whole("capture_ms", fields[3])?,
            receive_ms: whole("receive_ms", fields[4])?,
            expected: with_expected.then(|| fields[5].to_owned()),
        };
        if row.age_ms().is_none() {
            return Err(format!(
                "Line {line} was received at {} ms, before its capture at {} ms",
                row.receive_ms, row.capture_ms
            ));
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return Err("The recording has a header and no rows".into());
    }
    Ok(rows)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound {
    pub placement: String,
    pub unit: String,
    pub session: u32,
    pub limit_ms: u64,
}

impl Bound {
    pub fn installation(&self, session: u32) -> String {
        installation(&self.placement, session)
    }
}

pub fn installation(placement: &str, session: u32) -> String {
    format!("{placement}/{session}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub row: Row,
    pub verdict: Verdict,
}

impl Decision {
    pub fn line(&self) -> String {
        let r = &self.row;
        let expected = match &r.expected {
            Some(e) if e == self.verdict.word() => " · as the recording expected".to_owned(),
            Some(e) => format!(" · the recording expected {e}"),
            None => String::new(),
        };
        format!(
            "line {} · unit {} · session {} · sequence {} · age {} ms · {}{expected}",
            r.line,
            r.unit,
            r.session,
            r.sequence,
            r.age_ms().unwrap_or(0),
            self.verdict.word()
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rehearsal {
    pub recording: String,
    pub bound: Bound,
    pub decisions: Vec<Decision>,
    pub consumers_reached: usize,
    pub device_actions: usize,
    pub karma_grants: usize,
}

impl Rehearsal {
    pub fn accepted(&self) -> usize {
        self.decisions
            .iter()
            .filter(|d| d.verdict == Verdict::Accept)
            .count()
    }

    pub fn latest(&self) -> Option<&Row> {
        self.decisions
            .iter()
            .rev()
            .find(|d| d.verdict == Verdict::Accept)
            .map(|d| &d.row)
    }
}

pub fn observed(row: &Row, bound: &Bound, origin: &Origin) -> Observation<()> {
    let capture_ns = row.capture_ms.saturating_mul(MS);
    Observation {
        sensor: SensorRef::occurrence(&bound.placement).with_unit(&row.unit),
        installation: bound.installation(row.session),
        calibration: "none: a replayed row carries no calibration".into(),
        sequence: row.sequence,
        captured: Capture::local(capture_ns, 0),
        validity: Validity::spanning(capture_ns, bound.limit_ms.saturating_mul(MS)),
        origin: origin.clone(),
        value: (),
    }
}

pub fn rehearse(recording: &str, rows: &[Row], bound: &Bound) -> Rehearsal {
    rehearse_timed(recording, rows, bound, |_, row| {
        (Capture::local(row.capture_ms.saturating_mul(MS), 0), row.receive_ms.saturating_mul(MS))
    })
}

pub fn rehearse_timed(
    recording: &str,
    rows: &[Row],
    bound: &Bound,
    mut timing: impl FnMut(usize, &Row) -> (Capture, u64),
) -> Rehearsal {
    let origin = Origin::Replay {
        recording: recording.to_owned(),
    };
    let limit_ns = bound.limit_ms.saturating_mul(MS);
    let mut need = Requirement {
        unit: bound.unit.clone(),
        installation: bound.installation(bound.session),
        max_age_ns: limit_ns,
        origin: origin.clone(),
        last_sequence: None,
        now_ns: 0,
    };
    let consumer = ReplayConsumer;
    let mut decisions = Vec::with_capacity(rows.len());
    let (mut reached, mut actions, mut grants) = (0usize, 0usize, 0usize);
    for (index, row) in rows.iter().enumerate() {
        let mut obs = observed(row, bound, &origin);
        let (capture, now) = timing(index, row);
        obs.captured = capture;
        obs.validity = Validity::for_capture(&capture, limit_ns);
        need.now_ns = now;
        let verdict = observation::verdict(&obs, &need);
        if verdict == Verdict::Accept {
            need.last_sequence = Some(row.sequence);
        }
        let replayed = consumer.accept(&obs);
        reached = reached.saturating_add(replayed.consumers_reached);
        actions = actions.saturating_add(replayed.device_actions);
        grants = grants.saturating_add(replayed.karma_grants);
        decisions.push(Decision {
            row: row.clone(),
            verdict,
        });
    }
    Rehearsal {
        recording: recording.to_owned(),
        bound: bound.clone(),
        decisions,
        consumers_reached: reached,
        device_actions: actions,
        karma_grants: grants,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rehearsal_preserves_the_capture_bound_and_cannot_activate_a_camera() {
        let rows = (1..=4).map(|i| Row {
            line: i,
            unit: "head".into(),
            session: 1,
            sequence: i as u64,
            capture_ms: 1_000,
            receive_ms: if i == 2 { 1_098 } else { 1_090 },
            expected: None,
        }).collect::<Vec<_>>();
        let bound = Bound { placement: "p".into(), unit: "head".into(), session: 1, limit_ms: 100 };
        let recorded = rehearse_timed("camera", &rows, &bound, |index, row| {
            let at = row.capture_ms * MS;
            let clock = match index {
                2 => Capture::unbounded(at, at),
                3 => Capture::local(at, 10 * MS + 1),
                _ => Capture::local(at, 5 * MS),
            };
            (clock, row.receive_ms * MS)
        });
        let outcomes = recorded.decisions.iter().map(|d| d.verdict.word()).collect::<Vec<_>>();
        assert_eq!(outcomes, ["accept", "stale", "unusable", "stale"]);
        assert_eq!(recorded.latest(), Some(&rows[0]));
        assert_eq!(recorded.decisions[1].row, rows[1]);
        assert_eq!(recorded.consumers_reached + recorded.device_actions + recorded.karma_grants, 0);
        assert_eq!(rehearse("exact", &rows, &bound).accepted(), 4);
    }

    #[test]
    fn a_malformed_row_is_refused_by_its_line_and_never_skipped() {
        let text = "unit,session,sequence,capture_ms,receive_ms\nA,1,40,1000,1090\nA,1,x,1,2\n";
        assert!(parse(text).unwrap_err().starts_with("Line 3: sequence"));
        assert!(
            parse("unit,session,sequence,capture_ms,receive_ms\nA,1,1,100,90\n")
                .unwrap_err()
                .contains("before its capture")
        );
        assert!(parse("unit,session\nA,1\n").unwrap_err().contains("header"));
        assert!(parse("").unwrap_err().contains("empty"));
    }
}
