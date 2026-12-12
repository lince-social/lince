//! The host supplies an approved provider identity independently of the
//! project. Recheck it on the same connection before sending any training
//! records. The provider only ever sees the agreed training partition.
use super::{
    Config, Deadline, Digest, Endpoint, Example, Incoming, MAX_ROWS, Model, Outgoing, Split,
    transport,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub id: String,
    pub revision: String,
    pub checkpoint_format: String,
    pub max_rows: usize,
}

impl Provider {
    pub fn validate(&self) -> Result<(), String> {
        for field in [&self.id, &self.revision, &self.checkpoint_format] {
            if field.trim().is_empty() || field.len() > 128 || field.contains(char::is_control) {
                return Err("Invalid provider identity, revision or checkpoint format".into());
            }
        }
        if !(1..=MAX_ROWS).contains(&self.max_rows) {
            return Err("Invalid provider example limit".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Continuation {
    provider: Provider,
    task: Digest,
    epoch: u32,
    token: String,
}

impl Continuation {
    pub fn verify(&self, provider: &Provider, task: Digest, epoch: u32) -> Result<(), String> {
        provider.validate()?;
        if self.task != task
            || self.provider != *provider
            || self.epoch != epoch
            || self.token.is_empty()
            || self.token.len() > 8 << 20
        {
            return Err("Training cursor, provider or task revision changed".into());
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Training {
    provider: Provider,
    task: Digest,
    epoch: u32,
    /// Return an inert portable model (rules, composition, imported weights)
    /// or all three dense arrays, never both. No host path or executable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<Model>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    widths: Vec<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    weights: Vec<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    biases: Vec<Vec<f64>>,
    continuation: String,
}

pub(super) fn partition<'a>(
    rows: &'a [Example],
    config: &Config,
) -> Result<(Vec<&'a Example>, Config), String> {
    if rows.len() > MAX_ROWS {
        return Err("External fit exceeds 262144 rows".into());
    }
    config.validate_examples(rows)?;
    let splits = config.partitions(rows)?;
    let mut training = Vec::new();
    let mut settings = Config {
        seed: config.seed,
        hidden: config.hidden.clone(),
        epochs: config.epochs,
        learning_rate: config.learning_rate,
        batch: config.batch,
        loss: config.loss,
        ..Config::default()
    };
    for (i, row) in rows.iter().enumerate() {
        if splits.get(&row.episode) == Some(&Split::Train) {
            training.push(row);
            if let Some(mask) = config.masks.get(i) {
                settings.masks.push(mask.clone());
            }
            settings.splits.insert(row.episode, Split::Train);
        }
    }
    Ok((training, settings))
}

fn describe(stream: &mut super::UnixStream, timer: &Deadline<'_>) -> Result<Provider, String> {
    let Incoming::Description(provider) =
        transport::exchange(stream, Outgoing::Describe {}, timer)?
    else {
        return Err("Expected a trainer description".into());
    };
    provider.validate()?;
    Ok(provider)
}

impl Endpoint {
    pub fn describe(&self, stop: impl Fn() -> bool) -> Result<Provider, String> {
        let deadline = Deadline::new(self.timeout, &stop)?;
        describe(&mut transport::connect(&self.path)?, &deadline)
    }

    /// Submit exactly one epoch. Only the selected endpoint receives the
    /// opaque continuation and the approved training split. A refusal or
    /// timeout never retries or switches providers implicitly. A returned
    /// model is inert until Task::Verify completes in the registered worker.
    pub fn train(
        &self,
        provider: &Provider,
        task: Digest,
        previous: Option<&Continuation>,
        rows: &[Example],
        config: &Config,
        stop: impl Fn() -> bool,
    ) -> Result<(Model, Continuation), String> {
        let timer = Deadline::new(self.timeout, &stop)?;
        let epoch = match previous {
            None => 1,
            Some(cp) => {
                cp.verify(provider, task, cp.epoch)?;
                cp.epoch.checked_add(1).ok_or("Training epoch overflow")?
            }
        };
        let (examples, settings) = partition(rows, config)?;
        if examples.len() > provider.max_rows || epoch > config.epochs {
            return Err("Trainer row or epoch budget exceeded".into());
        }
        let mut stream = transport::connect(&self.path)?;
        if describe(&mut stream, &timer)? != *provider {
            return Err(
                "Trainer revision changed. Review the provider before transmitting examples".into(),
            );
        }
        let request = Outgoing::Train {
            provider,
            task,
            epoch,
            rows: examples,
            config: Box::new(settings),
            continuation: previous.map(|c| c.token.as_str()),
        };
        let Incoming::Training(result) = transport::exchange(&mut stream, request, &timer)? else {
            return Err("Expected a resumable training result".into());
        };
        let result = *result;
        let cp = Continuation {
            task: result.task,
            epoch: result.epoch,
            provider: result.provider,
            token: result.continuation,
        };
        cp.verify(provider, task, epoch)?;
        let model = match result.model {
            Some(m)
                if result.widths.is_empty()
                    && result.weights.is_empty()
                    && result.biases.is_empty() =>
            {
                m
            }
            Some(_) => return Err("Ambiguous provider model and weights".into()),
            None => Model::dense(result.widths, result.weights, result.biases)?,
        };
        if model.shape()? != (rows[0].input.len(), rows[0].target.len()) {
            return Err("External trainer returned a different model shape".into());
        }
        timer.check()?;
        Ok((model, cp))
    }
}
