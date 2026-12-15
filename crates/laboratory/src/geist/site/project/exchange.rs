//! Inert, content-checked site evidence. The archive deliberately contains
//! neither acquisition requests nor worker launch data. Reopening creates a
//! private branch without any active control, material grant or reservation.
use super::{Digest, INPUT_LIMIT, OUTPUT_LIMIT, Operation, Reply, Request, fingerprint};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SitePackage {
    pub version: u16,
    pub head: Digest,
    pub content: Digest,
    pub state: Reply,
}

impl SitePackage {
    pub fn export(head: Digest, state: Reply) -> Result<Self, String> {
        if head == [0;32] || state.source == [0;32] {
            return Err("Save a scenario before exporting".into());
        }
        state.world.validate()?;
        let version = 1u16;
        let content = fingerprint(&(version, head, &state), OUTPUT_LIMIT)?.0;
        Ok(Self { version, head, content, state })
    }

    pub fn draft(&self, owner: String, branch: u64) -> Result<Request, String> {
        if self.version != 1 || self.head == [0;32] || self.state.source == [0;32] || branch == 0
            || self.content != fingerprint(&(self.version,self.head,&self.state), OUTPUT_LIMIT)?.0
        {
            return Err("The site package changed or uses an unsupported version".into());
        }
        // Integrity is not authority. Derived observations retain their
        // capture metadata as evidence, with no connection to live sources.
        let world = self.state.world.fork(owner, branch)?;
        world.validate()?;
        let request = Request::new(world,vec![Operation::Audit]);
        fingerprint(&request, INPUT_LIMIT)?;
        Ok(request)
    }
}
