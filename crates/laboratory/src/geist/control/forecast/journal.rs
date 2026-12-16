//! Private, boundary-indexed recording. Store an observation once, including
//! the terminal sample. The training matrix is derived only after checking
//! every cause, half-open interval and generation in the recording.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub ns: u64,
    pub microstep: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boundary {
    pub id: Digest,
    pub at: Stamp,
    pub values: Vec<f64>,
    pub uncertainty_ns: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    /// At the first stamp the owner observes first, then applies impulses.
    /// A level remains effective until the next segment or interval end.
    pub start: Stamp,
    pub effective: Vec<f64>,
    #[serde(default)]
    pub impulses: Vec<f64>,
    pub source: Source,
    pub receipts: Vec<Digest>,
    #[serde(default)]
    pub proposed: Option<Vec<f64>>,
    #[serde(default)]
    pub legal: Option<Vec<bool>>,
    #[serde(default)]
    pub annotation: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interval {
    pub before: Digest,
    pub after: Digest,
    pub segments: Vec<Segment>,
    /// Known external forcing. Future outcomes do not belong in this vector.
    pub events: Vec<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Episode {
    pub id: u64,
    pub branch: u64,
    pub reset: u64,
    pub generation: Digest,
    pub boundaries: Vec<Boundary>,
    pub intervals: Vec<Interval>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    pub schema: Schema,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invariant_inputs: Vec<usize>,
    pub event_channels: Vec<Channel>,
    #[serde(default)]
    pub impulse_channels: Vec<Channel>,
    pub ordinary: Vec<f64>,
    pub period_ns: Option<u64>,
    /// A declared slot count keeps the encoding independent of held-out data.
    pub max_segments: usize,
    pub episodes: Vec<Episode>,
}

/// Untagged for compatibility with the original, flat archived dataset.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Recording {
    Journal(Journal),
    Original(Dataset),
}

impl Recording {
    pub(crate) fn dataset(self) -> Result<Dataset, String> {
        match self {
            Self::Journal(log) => log.compile(),
            Self::Original(data) => {
                data.validate()?;
                Ok(data)
            }
        }
    }
}

impl Episode {
    /// Append at a settled decision boundary. Do not mutate on an invalid
    /// join. A caller must start another episode after a reset or a gap.
    pub fn append(&mut self, interval: Interval, next: Boundary) -> Result<(), String> {
        let before = self.boundaries.last().ok_or("Record an initial observation")?;
        if self.intervals.len() >= 262_144 || self.boundaries.len() != self.intervals.len() + 1
            || before.id != interval.before || next.id != interval.after
            || next.id == before.id || before.at.ns >= next.at.ns
            || interval.segments.first().is_none_or(|s| s.start != before.at)
            || interval.segments.last().is_some_and(|s| s.start.ns >= next.at.ns)
            || interval.segments.windows(2).any(|s| s[0].start >= s[1].start)
        {
            return Err("Missing or inconsistent observation boundary".into());
        }
        self.intervals.push(interval);
        self.boundaries.push(next);
        Ok(())
    }
}

impl Journal {
    /// Lossless for ordinary single-level captures. The first and last
    /// timestamps are retained even if the two states have identical values.
    pub fn from_capture(data: Dataset) -> Result<Self, String> {
        data.validate()?;
        let mut episodes = Vec::<Episode>::new();
        let mut index = BTreeMap::<u64, usize>::new();
        for row in data.rows {
            if row.source == Source::Manual {
                return Err("Manual levels require an annotated journal".into());
            }
            let start = Stamp { ns: row.at_ns, microstep: 0 };
            let id = *index.entry(row.episode).or_insert_with(|| {
                let id = episodes.len();
                episodes.push(Episode {
                    id: row.episode, branch: 0, reset: 0, generation: row.generation,
                    boundaries: vec![Boundary {
                        id: row.before_id, at: start, values: row.before, uncertainty_ns: row.uncertainty_ns,
                    }],
                    intervals: vec![],
                });
                id
            });
            episodes[id].append(
                Interval {
                    before: row.before_id, after: row.after_id, events: row.events,
                    segments: vec![Segment {
                        start, effective: row.applied, impulses: vec![],
                        source: row.source, receipts: row.receipts, proposed: row.proposed,
                        legal: None, annotation: String::new(),
                    }],
                },
                Boundary {
                    id: row.after_id, values: row.after, uncertainty_ns: row.uncertainty_ns,
                    at: Stamp { ns: row.at_ns + row.duration_ns, microstep: 0 },
                },
            )?;
        }
        Ok(Self {
            schema: data.schema, invariant_inputs: data.invariant_inputs, event_channels: data.event_channels,
            impulse_channels: vec![], max_segments: 1, ordinary: data.ordinary,
            period_ns: data.period_ns, episodes,
        })
    }

    /// Multi-segment recordings have their own action contract. Timing,
    /// impulses and all level changes are explicit coordinates. A model for
    /// that contract cannot silently replace a single-level simulator.
    fn layout(&self) -> Result<Dataset, String> {
        self.schema.validate()?;
        let mut schema = self.schema.clone();
        let mut ordinary = self.ordinary.clone();
        let level = &self.schema.outputs;
        let pulse = &self.impulse_channels;
        if !(1..=16).contains(&self.max_segments)
            || self.max_segments.saturating_mul(level.len() + pulse.len() + 3) > 4096
            || !accepts(level, &ordinary) || pulse.iter().any(|c| !c.accepts(0.))
        {
            return Err("Invalid segment budget or ordinary waveform".into());
        }
        if self.max_segments > 1 || !pulse.is_empty() {
            let revision = fingerprint(
                &("geist/waveform/1", &self.schema, pulse, self.max_segments), 32 << 20,
            )?.0;
            schema.identity = format!("waveform/{}", blake3::Hash::from_bytes(revision));
            for i in 0..self.max_segments {
                if i > 0 {
                    schema.outputs.extend([
                        Channel::boolean(format!("segment{i}.present")),
                        Channel::real(format!("segment{i}.offset"), "ns", 0., 86_400_000_000_000.),
                        Channel::real(format!("segment{i}.microstep"), "1", 0., u32::MAX as f64),
                    ]);
                    ordinary.extend([0., 0., 0.]);
                    for (j, c) in level.iter().enumerate() {
                        schema.outputs.push(Channel {
                            name: format!("segment{i}.level{j}"), ..c.clone()
                        });
                    }
                    ordinary.extend_from_slice(&self.ordinary);
                }
                for (j, c) in pulse.iter().enumerate() {
                    schema.outputs.push(Channel {
                        name: format!("segment{i}.impulse{j}"), ..c.clone()
                    });
                    ordinary.push(0.);
                }
            }
        }
        let data = Dataset {
            invariant_inputs: self.invariant_inputs.clone(),
            schema, ordinary, event_channels: self.event_channels.clone(),
            period_ns: self.period_ns, rows: vec![],
        };
        data.contract()?;
        Ok(data)
    }

    pub fn compile(&self) -> Result<Dataset, String> {
        let mut data = self.layout()?;
        let count = self.episodes.iter().map(|e| e.intervals.len()).sum::<usize>();
        if count == 0 || count > 262_144 || count.saturating_mul(data.width()) > 4 << 20 {
            return Err("Invalid transition journal size".into());
        }
        fingerprint(self, 96 << 20)?;
        let owner = self.schema.digest()?;
        let generation = data.schema.digest()?;
        let mut seen = BTreeSet::new();
        data.rows.reserve(count);
        for e in &self.episodes {
            if e.generation != owner || !seen.insert(e.id) || e.intervals.is_empty()
                || e.boundaries.len() != e.intervals.len() + 1
            {
                return Err("Start a separate trajectory after a generation, branch or reset change".into());
            }
            for (edges, interval) in e.boundaries.windows(2).zip(&e.intervals) {
                let (a, b) = (&edges[0], &edges[1]);
                let first = interval.segments.first().ok_or("Missing effective action history")?;
                if (a.id, b.id) != (interval.before, interval.after)
                    || b.at.ns <= a.at.ns || first.start != a.at
                    || interval.segments.len() > self.max_segments
                    || interval.segments.windows(2).any(|pair| pair[0].start >= pair[1].start)
                {
                    return Err("Interval endpoints, action order or segmentation disagree".into());
                }
                let mut applied = data.ordinary.clone();
                let mut receipts = Vec::new();
                let mut offset = 0;
                for (i, seg) in interval.segments.iter().enumerate() {
                    if seg.start.ns >= b.at.ns || seg.receipts.is_empty()
                        || seg.receipts.len() + receipts.len() > 64
                        || !accepts(&self.schema.outputs, &seg.effective)
                        || !accepts(&self.impulse_channels, &seg.impulses)
                        || seg.proposed.as_ref().is_some_and(|v| {
                            v.len() != self.schema.outputs.len() || v.iter().any(|x| !x.is_finite())
                        })
                        || seg.legal.as_ref().is_some_and(|v| v.len() != self.schema.outputs.len())
                        || seg.source == Source::Refused && seg.proposed.is_none()
                        || seg.source == Source::Manual && seg.annotation.trim().is_empty()
                        || seg.annotation.len() > 4096
                    {
                        return Err("Missing provenance, mask, observation or effective segment".into());
                    }
                    receipts.extend_from_slice(&seg.receipts);
                    if i > 0 {
                        applied[offset..offset + 3].copy_from_slice(&[
                            1., (seg.start.ns - a.at.ns) as f64, f64::from(seg.start.microstep),
                        ]);
                        offset += 3;
                    }
                    for levels in [&seg.effective, &seg.impulses] {
                        applied[offset..offset + levels.len()].copy_from_slice(levels);
                        offset += levels.len();
                    }
                }
                // Additional requests and private masks are retained only in
                // the journal. The training coordinates are always applied.
                let proposed = first.proposed.as_ref().map(|request| {
                    let mut full = data.ordinary.clone();
                    full[..request.len()].copy_from_slice(request);
                    full
                });
                data.rows.push(Transition {
                    episode: e.id, generation, before_id: a.id, after_id: b.id,
                    at_ns: a.at.ns, duration_ns: b.at.ns - a.at.ns,
                    uncertainty_ns: a.uncertainty_ns.max(b.uncertainty_ns),
                    before: a.values.clone(), after: b.values.clone(),
                    proposed, applied, events: interval.events.clone(), source: first.source, receipts,
                });
            }
        }
        data.validate()?;
        Ok(data)
    }
}

impl Journal {
    /// Small human-entered logs use one line per settled boundary. Follow
    /// state coordinates with "->" and the measured levels held from there.
    /// Each episode ends with a separate observation and no outgoing level.
    /// The receipt hashes the annotation, both endpoints and effective
    /// levels. Its source is explicitly manual, never owner-confirmed.
    pub fn annotated(
        schema: Schema, ordinary: Vec<f64>, period_ns: Option<u64>,
        uncertainty_ns: u64, note:&str, table:&str,
    ) -> Result<Self,String> {
        schema.validate()?;
        if table.len()>1<<20 || note.trim().is_empty() || note.len()>512
            || !accepts(&schema.outputs,&ordinary) || schema.inputs.is_empty()
        {
            return Err("Supply a brief source note, ordinary levels and at most 1 MiB of readings".into());
        }
        let generation = schema.digest()?;
        let mut log = Self {schema,ordinary,period_ns,max_segments:1,invariant_inputs:vec![],
            event_channels:vec![],impulse_channels:vec![],episodes:vec![]};
        let mut pending:Option<Vec<f64>> = None;
        let mut used=BTreeSet::new();
        for (i,line) in table.lines().enumerate() {
            let line=line.trim();
            if line.is_empty() {continue;}
            let reason=||format!("Line {} needs an episode, time in ns, readings and any applied levels",i+1);
            let (left,right)=line.split_once("->").map_or((line,None),|(a,b)|(a,Some(b)));
            let mut readings=left.split_whitespace();
            let episode=readings.next().ok_or_else(reason)?.parse::<u64>().map_err(|_|reason())?;
            let ns=readings.next().ok_or_else(reason)?.parse::<u64>().map_err(|_|reason())?;
            let real=|token:&str|token.parse::<f64>().map_err(|_|reason());
            let values=readings.map(real).collect::<Result<Vec<_>,_>>()?;
            if !accepts(&log.schema.inputs,&values) {return Err(reason());}
            let id=fingerprint(&("manual-observation/1",generation,episode,ns,&values),262144)?.0;
            let boundary=Boundary{id,at:Stamp{ns,microstep:0},values,uncertainty_ns};
            if let Some(effective)=pending.take() {
                let e=log.episodes.last_mut().filter(|e|e.id==episode)
                    .ok_or("End each episode with a separate final observation")?;
                let first=e.boundaries.last().ok_or("Missing initial observation")?;
                let receipt=fingerprint(&("manual-receipt/1",note,first.id,id,&effective),262144)?.0;
                let segment=Segment {start:first.at,effective,impulses:vec![],source:Source::Manual,
                    receipts:vec![receipt],proposed:None,legal:None,annotation:note.to_owned()};
                let interval=Interval {before:first.id,after:id,segments:vec![segment],events:vec![]};
                e.append(interval,boundary)?;
            } else {
                if !used.insert(episode) || right.is_none() {
                    return Err(format!("Line {} needs a fresh episode and an outgoing interval",i+1));
                }
                log.episodes.push(Episode {
                    id:episode,branch:0,reset:0,generation,boundaries:vec![boundary],intervals:vec![],
                });
            }
            if let Some(levels)=right {
                let values=levels.split_whitespace().map(real).collect::<Result<Vec<_>,_>>()?;
                if !accepts(&log.schema.outputs,&values) {return Err(reason());}
                pending=Some(values);
            }
        }
        if pending.is_some() {return Err("Finish the last interval with a settled observation".into());}
        log.compile()?;
        Ok(log)
    }
}

#[cfg(test)]
mod manual {
    use super::*;

    #[test]
    fn table_input_records_manual_provenance_and_never_manufactures_a_terminal_action() {
        let schema = Schema {
            identity:"new part".into(),revision:7,
            inputs:vec![Channel::real("level","m",0.,2.)],
            outputs:vec![Channel::real("flow","m/s",-2.,2.)],
        };
        let parse=|text|Journal::annotated(schema.clone(),vec![0.],None,2,"meter log",text);
        let log=parse("1 0 0 -> 1\n1 1000000000 1 -> 0\n1 1500000000 1\n2 0 1 -> -1\n2 1000000000 0").unwrap();
        let data=log.compile().unwrap();
        assert_eq!(data.rows.len(),3);
        assert_eq!(data.rows[0].source,Source::Manual);
        assert_eq!(data.rows[0].after_id,data.rows[1].before_id);
        assert_ne!(data.rows[1].before_id,data.rows[1].after_id);
        assert_eq!(data.examples().unwrap()[1].input,[1.,0.,0.5]);
        for broken in ["1 0 1 -> 2","1 0 1 -> 2\n2 4 1","1 0 0 -> 3\n1 8 1",
            "1 0 0 -> 1\n1 8 1\n1 8 1 -> 0\n1 12 1"] {
            assert!(parse(broken).is_err());
        }
    }
}
