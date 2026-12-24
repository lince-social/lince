use lince_content::bus::{FieldId, RecordId, Request, SubDemand, SubId, Value};
use lince_content::reactive::RtExt;
use lince_content::world::World;
use serde_json::Value as J;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: RecordId,
    pub kind: Arc<str>,
    pub data: Rc<J>,
}

fn fields(w: &World) -> [Option<FieldId>; 2] {
    [w.schema.id("insight_kind"), w.schema.id("insight_data")]
}

pub fn open(w: &mut World, sub: SubId, query: Arc<str>) {
    let fields: Vec<FieldId> = fields(w).into_iter().flatten().collect();
    w.subscribe(
        sub,
        query,
        SubDemand {
            live: true,
            window: 0..u32::MAX,
            fields: fields.into(),
            keys_only: false,
        },
    );
}

pub fn close(w: &mut World, sub: SubId) {
    if w.store.subs.remove(&sub).is_some() {
        w.store.out.push(Request::Unsubscribe { sub });
    }
}

pub fn hold(
    w: &mut World,
    sub: SubId,
    holders: &Rc<Cell<u32>>,
    query: impl FnOnce(&mut World) -> Arc<str>,
) {
    if holders.get() == 0 {
        let query = query(w);
        open(w, sub, query);
    }
    holders.set(holders.get() + 1);
    let holders = holders.clone();
    w.on_cleanup(move |w| {
        holders.set(holders.get().saturating_sub(1));
        if holders.get() == 0 {
            close(w, sub);
        }
    });
}

fn text(w: &mut World, record: RecordId, field: Option<FieldId>) -> Arc<str> {
    match field.map(|f| w.cell(record, f)) {
        Some(Value::None) | None => Arc::from(""),
        Some(v) => v.display(),
    }
}

pub fn read(w: &mut World, sub: SubId) -> Vec<Row> {
    let [kind, data] = fields(w);
    let keys = w.sub_keys(sub);
    let records = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    keys.into_iter()
        .map(|key| {
            let id = records.get(&key).copied().unwrap_or(key);
            let data = text(w, id, data);
            Row {
                id,
                kind: text(w, id, kind),
                data: Rc::new(serde_json::from_str(&data).unwrap_or(J::Null)),
            }
        })
        .collect()
}

pub fn closed(w: &mut World, sub: SubId) -> Option<Arc<str>> {
    let _ = w.sub_keys(sub);
    w.store.subs.get(&sub).and_then(|s| s.closed.clone())
}
