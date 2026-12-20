//! Inventory text is untrusted, including fields read from a third party archive.
//! Regenerate public decisions and notices from typed data. Never pass a private
//! decision document, unknown field or payload binding straight through.
use super::{Decision, Review};
use crate::{
    Error,
    session::{Staged, sha256_hex},
};
use lince_ailuros_package::{Inventory, Item, Role};
use std::collections::{BTreeMap, BTreeSet};

pub fn public_text(text: &str) -> bool {
    if text.len() > 4096 || text.chars().any(|c| {
        c.is_control()
            || matches!(c,'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
    }) {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    if [
        "file:",
        "~/",
        "\\",
        "$home",
        "$xdg",
        "../",
        "%2f",
        "%5c",
        "%40",
        "%3a",
        "%25",
        "%userprofile%",
        "private key",
        "confidential",
        "non-disclosure",
        "nondisclosure",
        "do not disclose",
        "do not distribute",
        "password",
        "passwd",
        "passphrase",
        "credential",
        "access key",
        "api key",
        "api_key",
        "apikey",
        "api-key",
        "secret",
        "access_token",
        "refresh_token",
        "access-token",
        "sessionid",
        "session_id",
        "cookie:",
        "x-amz-",
        "x-goog-",
        "sharedaccesssignature",
        "private-key",
        "private_key",
        "begin rsa",
        "basic ",
        "pw=",
        "pwd=",
        "auth=",
        "key=",
        "aws_access",
        "akia",
        "xoxp-",
        "glpat-",
        "non disclosure",
        "internal use",
        "restricted terms",
        "commercial terms",
        "do not share",
        "bearer ",
        "authorization:",
        "token=",
        "token:",
        "token ",
        "token\"",
        "token'",
        "token%",
        "oauth",
        "signature=",
        "ssh-",
        "github_pat_",
        "ghp_",
        "sk_live_",
        "xoxb-",
        "/home/",
        "/users/",
        "/root/",
        "/tmp/",
        "/var/",
        "/opt/",
        "/etc/",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return false;
    }
    if super::absolute_path_in(text).is_some() {
        return false;
    }
    for token in lower.split_whitespace() {
        let token = token.trim_start_matches(['(', '[', '{', '"', '\'']);
        if let Some((scheme, authority)) = token.split_once("://") {
            if !matches!(scheme, "http" | "https")
                || authority.is_empty()
                || authority.starts_with('/')
                || authority.contains(['@', '?', '#'])
            {
                return false;
            }
        } else if token.starts_with('/')
            || token.contains(":/")
            || token.contains("=/")
            || token.contains("~\\")
            || token.contains("'/")
            || token.contains("{/")
            || token.contains(",/")
            || token.contains(";/")
            || token.contains("|/")
            || token.contains("@")
            || token.contains("(/")
            || token.contains("[/")
            || token.contains("\"/")
        {
            return false;
        }
        if matches!(
            token.trim_matches(|c: char| !c.is_ascii_alphanumeric()),
            "nda" | "token" | "private" | "internal"
        ) {
            return false;
        }
    }
    true
}
fn name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 192
        && public_text(value)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
}

pub fn portable_item(i: &Item) -> bool {
    let kind = i.kind.to_ascii_lowercase();
    if kind.contains("contract")
        || kind.contains("agreement")
        || !name(&i.id)
        || !name(&i.kind)
        || !public_text(&i.license)
        || !public_text(&i.redistribution)
        || !public_text(&i.revision)
        || !public_text(&i.origin)
        || !public_text(&i.source)
    {
        return false;
    }
    if !i
        .license
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-+() ".contains(&b))
    {
        return false;
    }
    i.affects
        .iter()
        .chain(&i.alternative)
        .chain(&i.reason)
        .chain(&i.digest_scope)
        .all(|t| public_text(t))
}
pub fn portable_decision(d: &Decision) -> bool {
    public_text(&d.recorded_by)
        && d.obligations.iter().all(|o| {
            public_text(&o.text)
                && o.covers.iter().all(|p| public_text(p))
                && (!o.kind.travels() || !o.text.trim().is_empty())
        })
        && d.evidence
            .iter()
            .all(|r| public_text(&r.project.0) && r.path().is_none_or(public_text))
}
fn placeholder(i: &Item) -> Item {
    let key = sha256_hex(i.id.as_bytes());
    Item {
        id: format!("withheld-{}", &key[..24]),
        kind: "withheld".into(),
        origin: "local review".into(),
        revision: "undisclosed".into(),
        source: "unavailable".into(),
        included: false,
        sha256: None,
        digest_scope: None,
        license: "unknown".into(),
        redistribution: "unverified".into(),
        alternative: None,
        reason: Some("Record withheld. Obtain a public declaration before adoption.".into()),
        affects: vec![format!("review excluded dependency {}", &key[..24])],
    }
}

impl Review {
    /// Return a portable inventory and a decision document with no free-form
    /// restrictions or references to the original machine. A change of scope
    /// or an omitted attachment cannot create a new permission.
    pub(crate) fn portable(
        &self,
        inv: &Inventory,
        members: &BTreeMap<String, Staged>,
        excluded: &BTreeSet<String>,
    ) -> Result<(Inventory, Vec<u8>), Error> {
        if inv.items.len() != self.at.len()
            || inv.items.iter().any(|i| {
                self.entry_of(&i.id)
                    .is_none_or(|e| e.input != super::declaration_pin(i))
            })
        {
            return Err(Error::Refused(
                "The inventory changed since the last review. Refresh the review before sharing."
                    .into(),
            ));
        }
        let mut share = Inventory::new(Vec::new());
        let mut keep = BTreeSet::new();
        for i in &inv.items {
            let decision = self.decision(&i.id);
            if !portable_item(i) || decision.is_some_and(|d| !portable_decision(d)) {
                share.items.push(placeholder(i));
                continue;
            }
            let mut public = i.clone();
            if i.included
                && (excluded.contains(&i.id)
                    || i.sha256.as_ref().is_some_and(|hash| {
                        !members.values().any(|f| f.digest == *hash)
                            && i.digest_scope.as_deref() != Some("member inside a supplier package")
                    }))
            {
                public.included = false;
                public.reason = Some(
                    "Withheld from this copy. Review the payload and all affected operations."
                        .into(),
                );
            }
            if public == *i
                && self
                    .entry_of(&i.id)
                    .is_some_and(|entry| entry.input == super::declaration_pin(i))
                && self.recorded_at.get(&i.id) == self.at.get(&i.id)
            {
                keep.insert(i.id.clone());
            }
            share.items.push(public);
        }
        // Validate generated IDs as well. A user-declared ID cannot impersonate
        // the placeholder of an undisclosed item.
        let share = Inventory::from_json(share.to_json()?.as_bytes())?;
        let mut safe = Self::from_inventory(&share);
        let mut deliverable = self.for_delivery(members);
        for missing in self.at.keys().filter(|id| !keep.contains(*id)) {
            deliverable.invalidate(missing);
        }
        for id in &keep {
            let Some(mut decision) = deliverable.decision(id).cloned() else {
                continue;
            };
            if !decision.accepted {
                continue;
            }
            for duty in &mut decision.obligations {
                // Only duties that must accompany a file carry the notice itself.
                if !duty.kind.travels() {
                    duty.text = duty.kind.id().to_owned();
                }
            }
            decision.evidence.retain(|r| {
                if !r.occurrence.is_empty() || !public_text(&r.project.0) {
                    return false;
                }
                match &r.key {
                    crate::objects::ObjectKey::Dependency { id } => keep.contains(id) && name(id),
                    crate::objects::ObjectKey::Source { path } => {
                        members.contains_key(path) && public_text(path)
                    }
                    // Runtime-only references cannot prove a run on a second installation.
                    _ => false,
                }
            });
            safe.record_for(decision, self.permissions(id))?;
            safe.pin_sources(id, |path| members.get(path));
        }
        for (path, member) in members {
            if member.role != Role::Derived && public_text(path) {
                safe.bind_payload(path, &member.digest)
            }
        }
        let bytes = safe.decisions_document()?;
        Ok((share, bytes))
    }
}
