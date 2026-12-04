use simulation::scenario::Scenario;
use std::sync::{Arc, OnceLock};

pub(super) struct Source {
    text: String,
    parsed: OnceLock<Result<Arc<Scenario>, String>>,
}
impl From<String> for Source {
    fn from(text: String) -> Self {
        Self {
            text,
            parsed: OnceLock::new(),
        }
    }
}
impl Source {
    pub(super) fn parsed(&self) -> Result<Arc<Scenario>, String> {
        self.parsed
            .get_or_init(|| {
                serde_json::from_str(&self.text)
                    .map(Arc::new)
                    .map_err(|error| error.to_string())
            })
            .clone()
    }
    pub(super) fn draft(&self) -> Result<Scenario, String> {
        self.parsed().map(|scenario| scenario.as_ref().clone())
    }
}
