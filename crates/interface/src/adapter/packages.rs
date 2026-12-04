//! Sand packages, as the Organ's component library reads them: this Organ's catalogue or a
//! contact's published one, and one package's manifest. The adapter computes them from the
//! engine's `SandPackage` operations and feeds them like Boards' queries (windows,
//! acknowledgements and resynchronisation as for any subscription); receiving one is an
//! allowlisted action (`actions`).
//!
//! | Query | Rows |
//! | --- | --- |
//! | `{"source":"sand-packages","organ":<uid or null>,"offset":0}` | one per package, a page of at most 32: `name`, `kind`, `author`, `execution`, `public`, `origin_verified`, `origin`, `version` |
//! | `{"source":"sand-package","package":<row id>}` | the package, one row: the same, with `permissions`, `licenses` (`[{"name","text"}]`), `credits` (`["…"]`) as JSON text, and `payload` (its composition document) |
//!
//! A package row's id stands for the package where it was listed: its Organ (`null`, this one)
//! and its identity (origin, id, version). Content names a package by that id alone — to inspect
//! it, or to receive it (`{"action":"sand-package","operation":"receive","package":<row id>}`) —
//! and never builds an identity itself.

use nucleus::sand_package::{Command, Entry, Identity, Manifest, Response};
use serde_json::{Value as J, json};

use crate::bus::RecordId;

/// A package query, as Content's subscription names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    /// A page of the catalogue of `organ` (`None`: this Organ's library) from `offset`.
    List { organ: Option<String>, offset: u32 },
    /// The package a catalogue row stands for.
    Inspect { package: RecordId },
}

/// A query resolved for the engine: a page, or the package's place and identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    List {
        organ: Option<String>,
        offset: u32,
    },
    Inspect {
        organ: Option<String>,
        identity: Identity,
    },
}

/// The package query `text` names, or why it cannot be read; `None` when it is not one.
pub fn parse(text: &str) -> Option<Result<Query, String>> {
    let value: J = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    let only = |fields: &[&str]| match object.keys().find(|key| !fields.contains(&key.as_str())) {
        Some(key) => Err(format!("this query has no field {key}")),
        None => Ok(()),
    };
    match object.get("source")?.as_str()? {
        "sand-packages" => Some(only(&["source", "organ", "offset"]).and_then(|()| {
            let organ = match object.get("organ") {
                None | Some(J::Null) => None,
                Some(J::String(organ)) => Some(organ.clone()),
                Some(_) => return Err("organ must be an Organ's uid or null".into()),
            };
            let offset = match object.get("offset") {
                None => 0,
                Some(offset) => offset
                    .as_u64()
                    .and_then(|o| u32::try_from(o).ok())
                    .ok_or("offset must be a count")?,
            };
            Ok(Query::List { organ, offset })
        })),
        "sand-package" => Some(only(&["source", "package"]).and_then(|()| {
            let package = object
                .get("package")
                .and_then(J::as_u64)
                .ok_or("package must be a package row's id")?;
            Ok(Query::Inspect { package })
        })),
        _ => None,
    }
}

/// The uid a package row stands for: where it was listed and its identity.
pub fn uid(organ: Option<&str>, identity: &Identity) -> String {
    format!(
        "sand-package\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
        organ.unwrap_or(""),
        identity.origin,
        identity.id,
        identity.version
    )
}

/// Where a package row was listed and its identity, from its uid.
pub fn place(uid: &str) -> Option<(Option<String>, Identity)> {
    let mut parts = uid.strip_prefix("sand-package\u{1f}")?.split('\u{1f}');
    let organ = parts.next()?;
    let identity = Identity {
        origin: parts.next()?.to_string(),
        id: parts.next()?.to_string(),
        version: parts.next()?.parse().ok()?,
    };
    if parts.next().is_some() {
        return None;
    }
    Some(((!organ.is_empty()).then(|| organ.to_string()), identity))
}

fn entry_row(organ: Option<&str>, entry: &Entry) -> J {
    json!({
        "uid": uid(organ, &entry.identity),
        "name": entry.name,
        "kind": entry.kind,
        "author": entry.author,
        "execution": entry.execution,
        "public": entry.public,
        "origin_verified": entry.origin_verified,
        "origin": entry.identity.origin,
        "version": entry.identity.version,
    })
}

fn manifest_row(
    organ: Option<&str>,
    manifest: &Manifest,
    payload: &str,
    public: bool,
    origin_verified: bool,
) -> J {
    json!({
        "uid": uid(organ, &manifest.identity),
        "name": manifest.name,
        "kind": manifest.kind,
        "author": manifest.author,
        "execution": manifest.execution,
        "public": public,
        "origin_verified": origin_verified,
        "origin": manifest.identity.origin,
        "version": manifest.identity.version,
        "permissions": json!(manifest.permissions).to_string(),
        "licenses": json!(manifest.licenses).to_string(),
        "credits": json!(manifest.credits).to_string(),
        "payload": payload,
    })
}

/// The engine's command for a resolved query.
pub fn command(query: &Resolved) -> Command {
    match query {
        Resolved::List { organ, offset } => Command::List {
            organ: organ.clone(),
            offset: *offset,
        },
        Resolved::Inspect { organ, identity } => Command::Inspect {
            organ: organ.clone(),
            identity: identity.clone(),
        },
    }
}

/// Sand packages as a computed subscription (`super::computed`). A contact's catalogue or
/// package is fetched once per subscription: nothing here tells when the contact changes it, so
/// only this Organ's own follows its data.
impl super::computed::Query for Resolved {
    fn concerns(
        &self,
        event: &super::computed::Event<'_>,
        _rows: Option<&[serde_json::Value]>,
    ) -> bool {
        let (Resolved::List { organ, .. } | Resolved::Inspect { organ, .. }) = self;
        organ.is_none() && event.data()
    }

    fn rows<'a>(&'a self, engine: &'a engine::Engine) -> super::computed::Rows<'a> {
        Box::pin(rows(engine, self))
    }
}

/// The rows of a resolved query, each with its `uid` and the catalogue's field names.
pub async fn rows(engine: &engine::Engine, query: &Resolved) -> Result<Vec<J>, String> {
    let action = engine::actions::Action::SandPackage {
        request: command(query),
    };
    let outcome = engine.act(action, None).await.map_err(|e| e.to_string())?;
    let response: Response =
        serde_json::from_value(outcome.data.ok_or("the engine answered nothing")?)
            .map_err(|e| e.to_string())?;
    let organ = match query {
        Resolved::List { organ, .. } | Resolved::Inspect { organ, .. } => organ.as_deref(),
    };
    match response {
        Response::Catalogue { entries, .. } => Ok(entries
            .iter()
            .map(|entry| entry_row(organ, entry))
            .collect()),
        Response::Package {
            package,
            public,
            origin_verified,
        } => Ok(vec![manifest_row(
            organ,
            &package.manifest,
            &package.payload,
            public,
            origin_verified,
        )]),
        Response::Saved { .. } => Err("the engine answered a save".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_are_read_strictly() {
        assert_eq!(
            parse(r#"{"source":"sand-packages","organ":null,"offset":32}"#),
            Some(Ok(Query::List {
                organ: None,
                offset: 32
            }))
        );
        assert_eq!(
            parse(r#"{"source":"sand-packages","organ":"r-organ"}"#),
            Some(Ok(Query::List {
                organ: Some("r-organ".into()),
                offset: 0
            }))
        );
        assert_eq!(
            parse(r#"{"source":"sand-package","package":7}"#),
            Some(Ok(Query::Inspect { package: 7 }))
        );
        for refused in [
            r#"{"source":"sand-packages","organ":3}"#,
            r#"{"source":"sand-packages","offset":-1}"#,
            r#"{"source":"sand-packages","where":[]}"#,
            r#"{"source":"sand-package"}"#,
            r#"{"source":"sand-package","package":"r-1"}"#,
        ] {
            assert!(matches!(parse(refused), Some(Err(_))), "{refused}");
        }
        for other in [
            r#"{"source":"record"}"#,
            "notices",
            r#"{"source":"sand-packagez"}"#,
        ] {
            assert!(parse(other).is_none(), "{other}");
        }
    }

    #[test]
    fn a_rows_uid_carries_its_place_and_identity() {
        let identity = Identity {
            origin: "r-origin".into(),
            id: "r-package".into(),
            version: 3,
        };
        for organ in [None, Some("r-contact")] {
            let uid = uid(organ, &identity);
            assert_eq!(
                place(&uid),
                Some((organ.map(str::to_string), identity.clone()))
            );
        }
        assert_eq!(place("r-plain"), None);
        assert_eq!(place("sand-package\u{1f}\u{1f}a\u{1f}b"), None);
        assert_eq!(place("sand-package\u{1f}\u{1f}a\u{1f}b\u{1f}x"), None);
    }
}
