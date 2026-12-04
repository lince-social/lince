//! Life's questions (`lince_life::runs::Ask`) on the adapter's runs: a question is asked of
//! the Cell in its own task and answered with plain JSON ([`Answer`]). One that follows the data
//! is answered again after each change of the Cell's data — three changes at once, then one a
//! second, as a Karma reading — and an unchanged answer sends nothing; nothing runs while the data
//! rests. Stop aborts the task at its next await.

use std::sync::Arc;
use std::time::Instant;

use lince_life::runs::{Answer, Ask};
use serde_json::Value as J;

use super::super::runs::{Run, RunCtx, Work};
use super::karma_runs::{due_after, hold};
use crate::bus::{Progress, Reply};

/// A question ready to be asked, about the Record whose uid is `record`.
pub struct Asked {
    pub ask: Ask,
    pub record: Option<String>,
}

impl Run for Asked {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, ctx: RunCtx) -> Work {
        Box::pin(async move {
            let Asked { ask, record } = *self;
            if !ask.follow {
                return answer(&engine, &ask.what, &ask.form, record.as_deref())
                    .await
                    .map(|v| Some(Reply::new(Answer(v))));
            }
            let mut shown: Option<J> = None;
            let mut due: Option<Instant> = None;
            loop {
                let v = answer(&engine, &ask.what, &ask.form, record.as_deref()).await?;
                if shown.as_ref() != Some(&v) {
                    ctx.progress(Progress {
                        partial: Some(Reply::new(Answer(v.clone()))),
                        ..Progress::default()
                    });
                    shown = Some(v);
                }
                ctx.changed().await;
                let wait = hold(due, Instant::now());
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                due = Some(due_after(due, Instant::now()));
            }
        })
    }
}

/// The Cell's answer to question `what`: each component's file answers its own.
async fn answer(
    engine: &engine::Engine,
    what: &str,
    form: &J,
    record: Option<&str>,
) -> Result<J, Arc<str>> {
    if let Some(a) = super::karma::answer(engine, what, form, record).await {
        return a;
    }
    if let Some(a) = super::firmware::answer(engine, what, form).await {
        return a;
    }
    Err(Arc::from("this question is not one the Program knows"))
}
