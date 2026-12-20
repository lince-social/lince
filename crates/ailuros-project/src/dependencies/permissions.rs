//! A local decision to use a dependency and the three possible deliveries.
use super::{Blocked, Review, Use};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Private,
    Project,
    Bundle,
    Manufacture,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    pub project: bool,
    pub bundle: bool,
    pub manufacture: bool,
}
impl Permissions {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut p = Self::default();
        for word in text.split(|c: char| c.is_whitespace() || c == ',') {
            match word {
                "" | "private" => {}
                "project" => p.project = true,
                "bundle" => p.bundle = true,
                "manufacture" => p.manufacture = true,
                _ => {
                    return Err(
                        "List any permitted acts using private, project, bundle or manufacture."
                            .into(),
                    );
                }
            }
        }
        Ok(p)
    }
}

pub(super) fn permits(text: &str) -> bool {
    matches!(
        text.trim().to_ascii_lowercase().as_str(),
        "permitted"
            | "allowed"
            | "permitted with attribution"
            | "allowed with attribution"
            | "permitted with notice"
            | "allowed with notice"
    )
}

impl Review {
    pub fn permissions(&self, id: &str) -> Permissions {
        self.permissions.get(id).copied().unwrap_or_default()
    }
    /// Approved acts describe permissions. Presence and tested independence are separate.
    pub fn approved(&self, id: &str, purpose: Purpose) -> bool {
        let Some(entry) = self.entry_of(id) else {
            return false;
        };
        let Some(d) = self.decision(id) else {
            return false;
        };
        if self.at.get(id) != self.recorded_at.get(id) || !d.accepted {
            return false;
        }
        if purpose == Purpose::Private {
            return d.covers(Use::Run);
        }
        if entry.unresolved
            || !entry.redistributable
            || entry.private_model
            || entry.private
            || !d.covers(Use::Redistribute)
            || entry.requires_notice && !d.obligations.iter().any(|ob| ob.kind.travels())
            || !super::privacy::portable_decision(d)
        {
            return false;
        }
        let p = self.permissions(id);
        match purpose {
            Purpose::Private => true,
            Purpose::Project => p.project && entry.kind != "tool-binary",
            Purpose::Bundle => {
                p.bundle && matches!(entry.kind.as_str(), "external-tool" | "tool-binary")
            }
            Purpose::Manufacture => p.manufacture,
        }
    }
    pub fn permits_bytes(&self, digest: &str, purpose: Purpose) -> bool {
        self.at.iter().any(|(id, pin)| {
            pin == digest
                && self.approved(id, purpose)
                && self.entry_of(id).is_some_and(|entry| entry.included)
        })
    }

    pub fn manufacturing_block(&self, id: &str) -> Option<Blocked> {
        if self.approved(id, Purpose::Manufacture) {
            return None;
        }
        Some(Blocked {
            item: id.into(),
            operation: "send manufacturing data".into(),
            reason: "no current permission to send the affected data to a workshop".into(),
            terms: self.terms(id).unwrap_or("undeclared").into(),
            replacement: Some(
                "review the process, select a different input or record manufacturing permission"
                    .into(),
            ),
        })
    }
}
