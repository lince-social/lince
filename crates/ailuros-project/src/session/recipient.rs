//! A recipient archive is a projection of a draft, with its own inventory.
//! All edits here are to the copy. The author's sources and grants are untouched.
mod components;
pub(super) use components::component_restrictions;
use super::{RecipientCopy, Session, Staged};
use crate::{
    Error,
    dependencies::{Purpose, Review, privacy::public_text},
};
use lince_ailuros_package::{Inventory, Role};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const NOTICES: &str = "requirements/notices.json";
const NOTICE_SCHEMA: &str = "ailuros.notices/1";
const DECISIONS: &str = "requirements/decisions.json";

/// A source declaration cannot make an executable travel as a drawing.
/// Unclaimed imported binaries and supplier material require their own review.
pub(super) fn guard(
    path: &str,
    file: &Staged,
    review: &Review,
    bundle: bool,
) -> Option<&'static str> {
    if !public_text(path) || file.producer.as_deref().is_some_and(|p| !public_text(p)) {
        return Some("private file identity");
    }
    let name = path.to_ascii_lowercase();
    // Keep local copies of review files private. Only the typed projection in
    // prepare may export a decision, even when a backup has a similar name.
    if name.starts_with("requirements/")
        && (name.ends_with("dependencies.json") || name.ends_with("decisions.json"))
        && !super::review_document(path)
    {
        return Some("unrecognized local review file");
    }
    let ext = name.rsplit('.').next().unwrap_or_default();
    if matches!(ext, "key" | "pem" | "p12" | "pfx" | "env" | "terms")
        || name.contains("/contracts/")
        || name.contains("/provisioning/")
    {
        return Some("private material");
    }
    let executable = matches!(
        ext,
        "exe" | "dylib" | "dll" | "so" | "com" | "bat" | "cmd" | "sh" | "ps1" | "wasm"
    ) || name.contains("/tools/")
        || file.bytes.starts_with(b"#!/")
        || file.bytes.starts_with(b"\x7fELF") && !name.starts_with("firmware/");
    let purpose = if executable {
        Purpose::Bundle
    } else {
        Purpose::Project
    };
    if executable && !bundle {
        return Some("separate tool bundle required");
    }
    let imported = path.starts_with("electronics/vendor/")
        || path.starts_with("mechanical/imports/")
        || path.starts_with("electronics/parts/")
        || path.contains("/vendor/")
        || path.starts_with("electronics/_personal/")
        || path.contains("/supplier/")
        || matches!(ext, "ttf" | "otf" | "woff" | "woff2" | "a")
        || matches!(ext, "lib" | "sub" | "cir" | "step" | "stp" | "wrl")
            && file.role != Role::Derived;
    if (executable || imported) && !review.permits_bytes(&file.digest, purpose) {
        return Some(if executable {
            "missing tool bundling permission"
        } else {
            "unreviewed imported asset"
        });
    }
    if (path.ends_with("/closure.json") || path.ends_with("/fork.json"))
        && path.starts_with(crate::parts::DIRECTORY)
    {
        let Ok(part) = crate::parts::pinned(path, &file.bytes) else {
            return Some("unreadable supplier package");
        };
        if part.files.iter().any(|artifact| {
            artifact.redistribute.says() != "allowed"
                || !review.permits_bytes(&artifact.sha256, Purpose::Project)
        }) {
            return Some("supplier package contains an unreviewed or restricted artifact");
        }
    }
    None
}

impl RecipientCopy {
    /// Omit the full closure of outputs that depended on an excluded or redacted input.
    /// A broken original reference still prevents sharing. Merely omitting an optional
    /// output does not prevent the recipient from opening the rest.
    fn propagate(&mut self, s: &Session) {
        let mut consumers: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (path, file) in &self.members {
            for input in &file.inputs {
                if !s.sources().contains_key(input) {
                    self.refusals
                        .push(format!("{path} refers to missing {input}"));
                }
                consumers
                    .entry(input.clone())
                    .or_default()
                    .push(path.clone());
            }
        }
        let mut queue: VecDeque<_> = s
            .sources()
            .iter()
            .filter(|(path, old)| {
                self.members
                    .get(*path)
                    .is_none_or(|v| v.digest != old.digest)
            })
            .map(|(p, _)| p.clone())
            .collect();
        while let Some(input) = queue.pop_front() {
            for path in consumers.remove(&input).into_iter().flatten() {
                if self.members.remove(&path).is_some() {
                    self.broken
                        .push(format!("{path} was made from withheld or revised {input}"));
                    self.derived_review.insert(path.clone(), input.clone());
                    queue.push_back(path);
                }
            }
        }
    }

    pub(super) fn prepare(
        &mut self,
        s: &Session,
        review: &Review,
        withheld: &[String],
    ) -> Result<(), Error> {
        // The scene's installation alone says nothing about power-off
        // or identification. A filtered archive must never turn a unit
        // under maintenance into a commissioned one.
        if s.bytes_of(crate::service::PATH).is_some() {
            let pair = [crate::scene::PATH, crate::service::PATH];
            if let Some(missing) = pair.iter().find(|p| !self.members.contains_key(**p)) {
                for path in pair {
                    if self.members.remove(path).is_some() {
                        self.withheld.push((path.into(), format!("requires {missing}")));
                        self.needs_review.push(format!("Review {path} with {missing}"));
                    }
                }
            }
        }
        let paths = self
            .members
            .keys()
            .filter(|p| crate::sources::DEPENDENCY_INVENTORY.claims(p).is_some())
            .cloned()
            .collect::<Vec<_>>();
        // The only decision bytes that can leave are the typed projection below.
        let had_decisions = self.members.contains_key(DECISIONS);
        self.members.retain(|path, _| {
            crate::sources::REQUIREMENT_DECISIONS.claims(path).is_none()
        });
        if paths.len() > 1 {
            self.members.retain(|path, _| !paths.contains(path));
            return Err(Error::Refused(
                "Consolidate the dependency inventories before sharing.".into(),
            ));
        }
        if let Some(path) = paths.first() {
            let file = self
                .members
                .remove(path)
                .ok_or_else(|| Error::Refused("Missing inventory.".into()))?;
            let inv = Inventory::from_json(&file.bytes)?;
            let mut excluded: BTreeSet<String> = withheld.iter().cloned().collect();
            excluded.extend(self.withheld.iter().map(|(_, id)| id.clone()));
            let (public, decisions) = review.portable(&inv, &self.members, &excluded)?;
            self.members.insert(
                path.clone(),
                Staged::new(public.to_json()?.into_bytes(), Role::Source),
            );
            if had_decisions {
                self.members
                    .insert(DECISIONS.into(), Staged::new(decisions, Role::Source));
            }
        } else if had_decisions || !review.items().is_empty() {
            return Err(Error::Refused(
                "A recipient needs the inventory for the recorded decisions.".into(),
            ));
        }
        // This runs after projection, so the reviewed pin is always compared
        // with the original, before the copy changes membership.
        crate::fmi::package::exclude_missing(s, &mut self.members)?;
        if let Some(old) = self.members.remove(NOTICES) {
            let doc = serde_json::from_slice::<serde_json::Value>(&old.bytes);
            if !doc.as_ref().is_ok_and(|r| r["schema"] == NOTICE_SCHEMA) {
                return Err(Error::Refused(
                    "Move the existing document before generating the notice list.".into(),
                ));
            }
        }
        if !self.notices.is_empty() {
            let notices: Vec<_> = self
                .notices
                .iter()
                .map(|n| {
                    serde_json::json!({
                        "kind":n.kind.id(),"covers":n.covers,"text":n.text
                    })
                })
                .collect();
            let bytes = serde_json::to_vec_pretty(
                &serde_json::json!({"schema":NOTICE_SCHEMA,"notices":notices}),
            )
            .map_err(|e| Error::Refused(e.to_string()))?;
            self.members
                .insert(NOTICES.into(), Staged::new(bytes, Role::Source));
        }
        self.propagate(s);
        for (path,reason) in super::derivation::stale(&self.members) {
            self.members.remove(&path);
            self.broken.push(format!("{path} · {reason}"));
            self.derived_review.insert(path, reason);
        }
        self.omitted_results = crate::study::portable::thin(s, &mut self.members)
            .map_err(Error::Refused)?;
        if !self.members.contains_key(s.entry()) {
            self.refusals.push(
                "The main project source is withheld. Choose another entry or review its terms."
                    .into(),
            )
        }
        Ok(())
    }
}
