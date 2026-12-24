use super::decode::Lease;
use super::{Descriptor, FeedError, Feeds, FrameMeta, FrameRef, RefRefused, SourceId, Viewer};

pub const REF_TTL_NS: u64 = 2_000_000_000;
pub const THUMB: [u32; 2] = [64, 48];
pub const CONTRAST: i32 = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperatorInfo {
    pub name: String,
    pub version: String,
    pub modality: String,
    pub frames: u32,
    pub outputs: Vec<String>,
    pub runs_on: String,
    pub needs_calibration: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Light {
    Off,
    Dim,
    On,
}

impl Light {
    pub fn of_level(level: f64) -> Light {
        if level < 60.0 {
            Light::Off
        } else if level < 150.0 {
            Light::Dim
        } else {
            Light::On
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Light::Off => "off",
            Light::Dim => "dim",
            Light::On => "on",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Fiote,
    Native,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Observation {
    pub source: SourceId,
    pub sequence: u64,
    pub generation: u32,
    pub capture_ns: Option<u64>,
    pub size: [u32; 2],
    pub model: String,
    pub light: Light,
    pub level: f64,
    pub object: Option<[f64; 2]>,
    pub confidence: f64,
    pub coverage: String,
    pub by: By,
}

pub trait Operator: Send + std::fmt::Debug {
    fn info(&self) -> OperatorInfo;
    fn run(&mut self, lease: &Lease, meta: &FrameMeta, by: By) -> Result<Observation, String>;
}

#[derive(Debug, Default)]
pub struct LightAndObject {
    pub runs: u64,
}

impl LightAndObject {
    pub const NAME: &'static str = "Light and object";
    pub const VERSION: &'static str = "1";
}

impl Operator for LightAndObject {
    fn info(&self) -> OperatorInfo {
        OperatorInfo {
            name: Self::NAME.into(),
            version: Self::VERSION.into(),
            modality: "luma image".into(),
            frames: 1,
            outputs: vec!["light state".into(), "object centre (image space)".into()],
            runs_on: "CPU, on a 64 × 48 sampling".into(),
            needs_calibration: false,
        }
    }

    fn run(&mut self, lease: &Lease, meta: &FrameMeta, by: By) -> Result<Observation, String> {
        let samples = lease
            .luma_sampled(THUMB)
            .ok_or("the frame could not be read")?;
        let mut sorted = samples.clone();
        sorted.sort_unstable();
        let level = f64::from(sorted[sorted.len() / 2]);
        let [w, h] = meta.size;
        let (tw, th) = (THUMB[0] as usize, THUMB[1] as usize);
        let (mut sx, mut sy, mut n, mut contrast) = (0f64, 0f64, 0u32, 0f64);
        for (k, v) in samples.iter().enumerate() {
            let d = i32::from(*v) - level as i32;
            if d.abs() > CONTRAST {
                let (i, j) = ((k % tw) as u64, (k / tw) as u64);
                sx += (i * u64::from(w) / tw as u64) as f64;
                sy += (j * u64::from(h) / th as u64) as f64;
                n += 1;
                contrast += f64::from(d.unsigned_abs());
            }
        }
        self.runs = self.runs.saturating_add(1);
        let object = (n > 0).then(|| [sx / f64::from(n), sy / f64::from(n)]);
        let confidence = if n > 0 {
            (contrast / f64::from(n) / 128.0).min(1.0)
        } else {
            0.0
        };
        Ok(Observation {
            source: meta.source,
            sequence: meta.sequence,
            generation: meta.generation,
            capture_ns: meta.capture_ns,
            size: meta.size,
            model: format!("{} {}", Self::NAME, Self::VERSION),
            light: Light::of_level(level),
            level,
            object,
            confidence,
            coverage: "the whole picture, in image space (no world mapping without calibration)"
                .into(),
            by,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub per_second: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub reference: FrameRef,
    pub descriptor: Descriptor,
    pub operators: Vec<OperatorInfo>,
    pub image: Option<Vec<u8>>,
    pub question: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub operator: String,
    pub reason: String,
}

pub trait Actor {
    fn answer(&mut self, ask: &Ask) -> Result<Choice, String>;
}

pub struct Scripted<F>(pub F);

impl<F> std::fmt::Debug for Scripted<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Scripted")
    }
}

impl<F: FnMut(&Ask) -> Result<Choice, String>> Actor for Scripted<F> {
    fn answer(&mut self, ask: &Ask) -> Result<Choice, String> {
        (self.0)(ask)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub reference: FrameRef,
    pub operator: String,
    pub reason: String,
    pub by: By,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Feed(FeedError),
    Reference(RefRefused),
    Budget {
        next_ns: u64,
    },
    Actor(String),
    NoOperator(String),
    Operator(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Feed(e) => write!(f, "{e}"),
            Refusal::Reference(r) => write!(f, "{r}"),
            Refusal::Budget { .. } => f.write_str("over the inspection budget"),
            Refusal::Actor(why) => write!(f, "Fiote gave no choice: {why}"),
            Refusal::NoOperator(name) => write!(f, "no operator named {name}"),
            Refusal::Operator(why) => write!(f, "the operator failed: {why}"),
        }
    }
}

#[derive(Debug)]
pub struct Inspector {
    operators: Vec<Box<dyn Operator>>,
    budget: Budget,
    last_ns: Option<u64>,
    pub runs: u64,
    pub refused: u64,
}

impl Inspector {
    pub fn new(operators: Vec<Box<dyn Operator>>, budget: Budget) -> Inspector {
        Inspector {
            operators,
            budget,
            last_ns: None,
            runs: 0,
            refused: 0,
        }
    }

    pub fn offer(&self) -> Vec<OperatorInfo> {
        self.operators.iter().map(|o| o.info()).collect()
    }

    fn period_ns(&self) -> u64 {
        1_000_000_000 / u64::from(self.budget.per_second.max(1))
    }

    fn within_budget(&mut self, now_ns: u64) -> Result<(), Refusal> {
        if let Some(last) = self.last_ns {
            let next_ns = last.saturating_add(self.period_ns());
            if now_ns < next_ns {
                self.refused = self.refused.saturating_add(1);
                return Err(Refusal::Budget { next_ns });
            }
        }
        Ok(())
    }

    fn operator(&self, name: &str) -> Option<usize> {
        self.operators.iter().position(|o| o.info().name == name)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the ask's parts, each one explicit"
    )]
    pub fn ask(
        &mut self,
        feeds: &mut Feeds,
        source: SourceId,
        viewer: Viewer,
        fiote: &mut dyn Actor,
        question: &str,
        pixels_to_provider: bool,
        now_ns: u64,
    ) -> Result<Pending, Refusal> {
        self.within_budget(now_ns)?;
        let descriptor = feeds
            .descriptor(source)
            .cloned()
            .ok_or(Refusal::Reference(RefRefused::NoSource))?;
        let reference = feeds
            .frame_ref(source, viewer, now_ns, REF_TTL_NS)
            .map_err(Refusal::Reference)?;
        let image = if pixels_to_provider {
            feeds
                .peek(&reference, now_ns)
                .ok()
                .and_then(|l| l.luma_sampled(THUMB))
        } else {
            None
        };
        let ask = Ask {
            reference: reference.clone(),
            descriptor,
            operators: self.offer(),
            image,
            question: question.to_string(),
        };
        let choice = match fiote.answer(&ask) {
            Ok(c) => c,
            Err(why) => {
                feeds.release_ref(&reference);
                return Err(Refusal::Actor(why));
            }
        };
        if self.operator(&choice.operator).is_none() {
            feeds.release_ref(&reference);
            return Err(Refusal::NoOperator(choice.operator));
        }
        Ok(Pending {
            reference,
            operator: choice.operator,
            reason: choice.reason,
            by: By::Fiote,
        })
    }

    pub fn native(
        &mut self,
        feeds: &mut Feeds,
        source: SourceId,
        viewer: Viewer,
        operator: &str,
        now_ns: u64,
    ) -> Result<Pending, Refusal> {
        self.within_budget(now_ns)?;
        if self.operator(operator).is_none() {
            return Err(Refusal::NoOperator(operator.to_string()));
        }
        let reference = feeds
            .frame_ref(source, viewer, now_ns, REF_TTL_NS)
            .map_err(Refusal::Reference)?;
        Ok(Pending {
            reference,
            operator: operator.to_string(),
            reason: "chosen in the inspector".into(),
            by: By::Native,
        })
    }

    pub fn run(
        &mut self,
        feeds: &mut Feeds,
        pending: Pending,
        now_ns: u64,
    ) -> Result<Observation, Refusal> {
        if let Err(over) = self.within_budget(now_ns) {
            feeds.release_ref(&pending.reference);
            return Err(over);
        }
        let lease = feeds
            .resolve(&pending.reference, now_ns)
            .map_err(Refusal::Reference)?;
        let index = self
            .operator(&pending.operator)
            .ok_or_else(|| Refusal::NoOperator(pending.operator.clone()))?;
        self.last_ns = Some(now_ns);
        let seen = self.operators[index]
            .run(&lease, &pending.reference.meta, pending.by)
            .map_err(Refusal::Operator);
        drop(lease);
        if seen.is_ok() {
            self.runs = self.runs.saturating_add(1);
        }
        seen
    }
}

#[cfg(test)]
mod tests;
