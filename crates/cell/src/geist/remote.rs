use super::*;
use serde::{Deserialize, Serialize};

#[cfg(any(not(target_os = "linux"), test))]
pub(super) mod client;
#[cfg(any(not(target_os = "linux"), test))]
pub(super) mod examples;

pub(super) const VERSION: u32 = 2;

pub(super) fn strip_project_sources(value: &mut Value) -> bool {
    fn visit(value: &mut Value, project: bool) -> bool {
        let mut removed = false;
        match value {
            Value::Object(fields) => {
                if project
                    || (fields.contains_key("problem")
                        && fields.contains_key("config")
                        && fields.contains_key("rows"))
                {
                    removed = fields.remove("sources").is_some();
                }
                for (name, field) in fields {
                    removed |= visit(field, name == "project");
                }
            }
            Value::Array(items) => {
                for item in items {
                    removed |= visit(item, project);
                }
            }
            _ => {}
        }
        removed
    }
    visit(value, false)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Block {
    pub instance: String,
    pub cursor: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg(target_os = "linux")]
pub(super) struct Envelope {
    pub version: u32,
    pub nonce: String,
    pub channel: String,
    pub block: Option<Block>,
    pub work: Request,
}

impl Private {
    #[cfg(any(not(target_os = "linux"), test))]
    pub(super) fn channel(&self) -> Result<String, String> {
        let path = self.0.join("outbound-laboratory.json");
        if let Some(id) = archive::load(&path)? {
            return Ok(id);
        }
        let _lock = self.lock("outbound-laboratory")?;
        if let Some(id) = archive::load(&path)? {
            return Ok(id);
        }
        let id = nucleus::new_uid("channel");
        archive::write(&path, &id)?;
        Ok(id)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn pin_channel(&self, channel: &str) -> Result<(), String> {
        if !nucleus::valid_uid(channel, "channel") {
            return Err("Invalid private Laboratory channel".into());
        }
        let path = self.0.join("inbound-laboratory.json");
        let expected = digest(&channel)?;
        let accepted = match archive::load::<String>(&path)? {
            Some(id) => id,
            None => {
                let _lock = self.lock("inbound-laboratory")?;
                if let Some(id) = archive::load::<String>(&path)? {
                    id
                } else {
                    archive::write(&path, &expected)?;
                    return Ok(());
                }
            }
        };
        if accepted != expected {
            return Err(
                "Use a separate private Laboratory directory and socket for each principal".into(),
            );
        }
        Ok(())
    }
}
