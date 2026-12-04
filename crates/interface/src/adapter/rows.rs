//! Rows of the backend's revisioned results (`nucleus::rows`) as Content's rows: Record uids as
//! Record ids, field names as field ids, JSON values as Content's values.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use smallvec::SmallVec;

use crate::bus::{FieldId, RecordId, Row, Value};
use crate::fields;

/// Record uids ↔ the numbers Content keys its store by. A Record's id is the backend's fixed row
/// key of its uid (`nucleus::rows::key_of`, transport D3.3): the same in every process and every
/// run, so state kept per Record (a card's accordion) can be saved by id, and the key of a
/// Record's first row in any result is its id, so membership in a keys-only result needs no row.
/// Runtime only: the saved scene keeps uids (R17).
#[derive(Debug, Default)]
pub struct Interner {
    by_uid: HashMap<Arc<str>, RecordId>,
    /// Secondary Cells share the public id space, while their private lookup tables expose
    /// only their own Records. The same uid in two Cells must have two scalar/text stores.
    namespace: Option<(Arc<str>, Arc<std::sync::Mutex<Interner>>)>,
    origins: HashMap<RecordId, Arc<str>>,
    cells: HashMap<Arc<str>, HashMap<Arc<str>, RecordId>>,
    uids: HashMap<RecordId, Arc<str>>,
    /// Two uids with one key (about 2⁻⁶⁴ per pair): the later one takes the next free number.
    pub clashes: u64,
}

impl Interner {
    pub fn in_cell(source: Arc<str>, primary: Arc<std::sync::Mutex<Interner>>) -> Self {
        Self {
            namespace: Some((source, primary)),
            ..Self::default()
        }
    }

    pub(super) fn cell_namespace(&self) -> Option<&Arc<str>> {
        self.namespace.as_ref().map(|(source, _)| source)
    }

    pub fn is_practice(&self) -> bool {
        self.namespace.is_some()
    }

    pub fn source(&self, record: RecordId) -> Option<&Arc<str>> {
        self.origins.get(&record)
    }

    pub fn scoped_id(&mut self, source: &Arc<str>, uid: &str) -> RecordId {
        if let Some(&id) = self.cells.get(source).and_then(|uids| uids.get(uid)) {
            return id;
        }
        let id = self.free_id(&format!("practice/{source}/{uid}"));
        let uid: Arc<str> = uid.into();
        self.uids.insert(id, uid.clone());
        self.origins.insert(id, source.clone());
        self.cells
            .entry(source.clone())
            .or_default()
            .insert(uid, id);
        id
    }

    /// The id of `uid`.
    pub fn id(&mut self, uid: &str) -> RecordId {
        if let Some(id) = self.by_uid.get(uid) {
            return *id;
        }
        if let Some((source, primary)) = &self.namespace {
            let id = primary
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .scoped_id(source, uid);
            let uid: Arc<str> = uid.into();
            self.by_uid.insert(uid.clone(), id);
            self.uids.insert(id, uid);
            return id;
        }
        let id = self.free_id(uid);
        let uid: Arc<str> = Arc::from(uid);
        self.uids.insert(id, Arc::clone(&uid));
        self.by_uid.insert(uid, id);
        id
    }

    fn free_id(&mut self, key: &str) -> RecordId {
        let mut id = nucleus::rows::key_of(key).0;
        while self.uids.contains_key(&id) {
            self.clashes += 1;
            id = id.wrapping_add(1);
        }
        id
    }

    /// The uid of an id.
    pub fn uid(&self, id: RecordId) -> Option<&Arc<str>> {
        self.uids.get(&id)
    }
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` date (also the date part of a timestamp).
pub fn days(text: &str) -> Option<i32> {
    let date = text.get(..10)?;
    let mut parts = date.split('-');
    let (y, m, d) = (
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || date.as_bytes().get(4) != Some(&b'-') {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    i32::try_from(era * 146_097 + doe - 719_468).ok()
}

/// The `YYYY-MM-DD` date of a day count (civil from days, H. Hinnant): the inverse of [`days`].
pub fn date(days: i32) -> String {
    let z = i64::from(days) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The calendar's `source_record`: the Record a forecast came from, as Content's id.
static SOURCE_RECORD: LazyLock<Option<FieldId>> = LazyLock::new(|| fields::id("source_record"));
/// Lists of Records as Content's ids: a concept's `parents` and `linguas`, a message's
/// `transcript` and `mentions` (Boards' round 3).
static ID_LISTS: LazyLock<[Option<FieldId>; 4]> = LazyLock::new(|| {
    [
        fields::id("parents"),
        fields::id("linguas"),
        fields::id("transcript"),
        fields::id("mentions"),
    ]
});

/// A JSON value of `field` as Content's value. Dates become day counts; a quantity given as text
/// (an exact decimal) a number; links the Record ids of their other ends, once each; a source
/// Record its id.
pub fn value(field: FieldId, v: &serde_json::Value, interner: &mut Interner) -> Value {
    use serde_json::Value as J;
    match v {
        J::Null => Value::None,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap_or(0.0)),
        },
        J::String(s) if matches!(field, fields::START_DATE | fields::DUE_DATE) => {
            days(s).map_or_else(|| Value::Text(Arc::from(s.as_str())), Value::Date)
        }
        J::String(s) if field == fields::QUANTITY => s
            .parse::<f64>()
            .map_or_else(|_| Value::Text(Arc::from(s.as_str())), Value::Float),
        J::String(s) if Some(field) == *SOURCE_RECORD => Value::Ids(Arc::from([interner.id(s)])),
        J::String(s) => Value::Text(Arc::from(s.as_str())),
        J::Array(items) if Some(field) == *super::records::ASSIGNEES => {
            super::records::assignees(items, interner)
        }
        J::Array(items) if ID_LISTS.contains(&Some(field)) => {
            let mut ids: Vec<RecordId> = Vec::with_capacity(items.len());
            for uid in items.iter().filter_map(J::as_str) {
                let id = interner.id(uid);
                if !ids.contains(&id) || Some(field) == ID_LISTS[3] {
                    ids.push(id);
                }
            }
            Value::Ids(Arc::from(ids))
        }
        J::Array(items) if field == fields::LINKS => {
            let mut ids: Vec<RecordId> = Vec::with_capacity(items.len());
            for item in items {
                if let Some(other) = item.get("other").and_then(J::as_str) {
                    let id = interner.id(other);
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
            }
            Value::Ids(Arc::from(ids))
        }
        other => Value::Text(Arc::from(other.to_string())),
    }
}

/// A backend row as Content's row; `None` for a row without a Record id. Fields the catalogue
/// does not know are counted in `unknown` and left out.
pub fn row(r: &nucleus::rows::Row, interner: &mut Interner, unknown: &mut u64) -> Option<Row> {
    let record = interner.id(r.id.as_deref()?);
    let mut values: SmallVec<[(FieldId, Value); 8]> = SmallVec::new();
    for (name, v) in &r.values {
        if name == "uid" {
            continue;
        }
        match fields::id(name) {
            Some(field) => values.push((field, value(field, v, interner))),
            None => *unknown += 1,
        }
    }
    values.sort_by_key(|(f, _)| *f);
    Some(Row {
        key: r.key.0,
        record,
        rev: r.rev,
        values,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dates_both_ways() {
        assert_eq!(days("1970-01-01"), Some(0));
        assert_eq!(days("2026-11-24"), Some(20_781));
        assert_eq!(days("2026-11-24T10:00:00Z"), Some(20_781));
        assert_eq!(days("2000-03-01"), Some(11_017));
        assert_eq!(days("not a date"), None);
        for d in [-700_000, -1, 0, 59, 60, 11_016, 11_017, 20_781, 2_932_896] {
            assert_eq!(days(&date(d)), Some(d), "{}", date(d));
        }
        assert_eq!(date(20_781), "2026-11-24");
    }

    #[test]
    fn a_concepts_parents_and_linguas_are_record_ids() {
        let mut interner = Interner::default();
        let parents = fields::id("parents").expect("parents");
        let got = value(
            parents,
            &serde_json::json!(["c_a", "c_b", "c_a"]),
            &mut interner,
        );
        let (a, b) = (interner.id("c_a"), interner.id("c_b"));
        assert_eq!(got, Value::Ids(Arc::from([a, b])));
        let linguas = fields::id("linguas").expect("linguas");
        assert_eq!(
            value(linguas, &serde_json::json!([]), &mut interner),
            Value::Ids(Arc::from([]))
        );
    }

    #[test]
    fn a_messages_mentions_keep_their_order_and_repeats() {
        let mut interner = Interner::default();
        let mentions = fields::id("mentions").expect("mentions");
        let got = value(
            mentions,
            &serde_json::json!(["r_a", "r_b", "r_a"]),
            &mut interner,
        );
        let (a, b) = (interner.id("r_a"), interner.id("r_b"));
        assert_eq!(
            got,
            Value::Ids(Arc::from([a, b, a])),
            "one id per link, as the body has them"
        );
        let parents = fields::id("parents").expect("parents");
        assert_eq!(
            value(parents, &serde_json::json!(["r_a", "r_a"]), &mut interner),
            Value::Ids(Arc::from([a])),
            "other lists stay sets"
        );
    }

    #[test]
    fn record_ids_are_the_backends_row_keys() {
        let mut interner = Interner::default();
        let a = interner.id("r_A");
        assert_eq!(
            a,
            nucleus::rows::key_of("r_A").0,
            "the key of a Record's first row is its id"
        );
        assert_eq!(interner.id("r_A"), a);
        assert_eq!(interner.uid(a).map(|u| &**u), Some("r_A"));
        assert_eq!(interner.uids.len(), 1);
    }

    #[test]
    fn backend_rows_become_record_ids_and_fields() {
        let mut interner = Interner::default();
        let values = json!({"uid": "r_B", "head": "Review", "quantity": "2.5", "due_date": "2026-11-30", "mystery": 1,
            "links": [{"other": "r_A", "from": "r_B", "to": "r_A"}, {"other": "r_C"}, {"other": "r_A"}]});
        let backend = nucleus::rows::Row {
            key: nucleus::rows::key_of("r_B"),
            id: Some(Arc::from("r_B")),
            rev: 7,
            values: values.as_object().cloned().unwrap_or_default(),
        };
        let mut unknown = 0;
        let out = row(&backend, &mut interner, &mut unknown).expect("a Record row");
        assert_eq!(
            unknown, 1,
            "\"mystery\" is not a field; the uid is the Record id"
        );
        assert_eq!(out.key, backend.key.0);
        assert_eq!(out.record, interner.id("r_B"));
        assert_eq!(out.rev, 7);
        assert_eq!(
            out.values.iter().map(|(f, _)| *f).collect::<Vec<_>>(),
            [
                fields::HEAD,
                fields::QUANTITY,
                fields::DUE_DATE,
                fields::LINKS
            ]
        );
        assert_eq!(out.values[1].1, Value::Float(2.5));
        assert_eq!(out.values[2].1, Value::Date(20_787));
        let (a, c) = (interner.id("r_A"), interner.id("r_C"));
        assert_eq!(out.values[3].1, Value::Ids(Arc::from([a, c])));
        let anonymous = nucleus::rows::Row {
            id: None,
            ..backend
        };
        assert_eq!(row(&anonymous, &mut interner, &mut unknown), None);
    }
}
