//! IDE saves the whole input as text, including incomplete designs. Only an
//! explicit study may elaborate it. Device programming has no source handler.
use super::*;
pub(super) struct Logic;
const FAMILY: Family = Family {
    id: "logic-source",
    directory: "logic/",
    extensions: &[
        ".sv", ".svh", ".sdc", ".pcf", ".xdc", ".lpf", ".hex", ".mem",
        ".bond.json", ".qualification.json", ".process.json", ".cell.json", ".lib", ".lef", ".rules", ".models", ".map", ".pvt", ".kit", ".cells", ".rcx", ".terms",
    ],
    role: Role::Source,
    operations: &["read", "edit-text"],
};
impl SourceHandler for Logic {
    fn family(&self) -> &'static Family {
        &FAMILY
    }
    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if let Support::ReadOnly { reason } = self.support(bytes) {
            return Err(Error::Unsupported {
                what: path.into(),
                reason,
            });
        }
        Ok(())
    }
    fn support(&self, bytes: &[u8]) -> Support {
        if bytes.len() > 2 * 1024 * 1024
            || bytes.contains(&0)
            || std::str::from_utf8(bytes).is_err()
        {
            Support::read_only("Edit a UTF-8 design or constraint file of up to 2 MiB.")
        } else {
            Support::Writable
        }
    }
    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let ObjectKey::Source { path } = key else {
            return Err(Error::Refused("Select a logic source.".into()));
        };
        self.validate(path, bytes)?;
        Ok(Resolved {
            object: ObjectRef::new(project.clone(), vec![], Discipline::Logic, key.clone())?,
            revision: None,
            kind: key.kind(),
            value: None,
            links: vec![],
        })
    }
}
