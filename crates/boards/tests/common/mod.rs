//! What every board test shares: a headless Content over the stage double, the Program's field
//! catalogue, and helpers that feed the store as the backend would.

#![allow(
    dead_code,
    reason = "each test binary uses a different part of the helpers"
)]

use lince_boards::Boards;
use lince_content::bus::{
    Body, Delta, Envelope, FieldCatalogue, ListOp, Patch, Receipt, Row, Snapshot, Value,
};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::text::face_from_bytes;
use smallvec::SmallVec;
use std::sync::Arc;

pub const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

/// The Program's interim field numbering (`crates/interface/src/fields.rs`), and the boards' fields (`lince_boards::FIELDS`) numbered after them.
pub const FIELDS: [(&str, u32); 53] = [
    ("head", 1),
    ("body", 2),
    ("quantity", 3),
    ("kind", 4),
    ("slug", 5),
    ("concept", 6),
    ("unit", 7),
    ("place", 8),
    ("organ", 9),
    ("start_date", 10),
    ("due_date", 11),
    ("created_at", 12),
    ("updated_at", 13),
    ("revision", 14),
    ("assertions", 15),
    ("links", 16),
    ("extension", 17),
    ("source", 30),
    ("message", 31),
    ("occurrences", 32),
    ("last_seen", 33),
    ("predicate", 34),
    ("predicate_id", 35),
    ("target", 36),
    ("address", 37),
    ("amount", 38),
    ("unit_name", 39),
    ("role", 40),
    ("name", 41),
    ("original_name", 42),
    ("concept_id", 43),
    ("origin", 44),
    ("source_record", 45),
    ("author_name", 46),
    ("message_state", 47),
    ("visibility", 48),
    ("concept_count", 49),
    ("organ_count", 50),
    ("permanent", 51),
    ("parents", 52),
    ("linguas", 53),
    ("language", 54),
    ("preferred", 55),
    ("personal", 56),
    ("definition", 57),
    ("privacy", 58),
    ("parts", 59),
    ("plan", 60),
    ("tool", 61),
    ("transcript", 62),
    ("mentions", 63),
    ("delivery", 64),
    ("delivery_error", 65),
];

pub fn catalogue() -> FieldCatalogue {
    FieldCatalogue::new(&FIELDS)
}

pub fn field(name: &str) -> u32 {
    FIELDS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, id)| *id)
        .expect("a known field")
}

/// A stage double over one 1920 × 1080 output, with the catalogue and the boards installed.
pub fn setup() -> (StageDouble, Boards) {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato loads"));
    let (c, block) = headless_content(Arc::new(db)).expect("headless content");
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    d.w().schema = catalogue();
    let b = Boards::install(d.w());
    (d, b)
}

/// A row of a Record with these named values.
pub fn row(record: u64, values: &[(&str, Value)]) -> Row {
    let mut v: SmallVec<[(u32, Value); 8]> =
        values.iter().map(|(n, x)| (field(n), x.clone())).collect();
    v.sort_by_key(|x| x.0);
    Row {
        key: record,
        record,
        rev: 1,
        values: v,
    }
}

/// The backend's first answer to subscription `sub`.
pub fn snapshot(d: &mut StageDouble, sub: u32, rev: u64, rows: Vec<Row>) {
    let keys: Vec<u64> = rows.iter().map(|r| r.key).collect();
    let n = keys.len() as u32;
    d.c.bus.push_back(Envelope {
        stamp: rev,
        body: Body::Snapshot(Box::new(Snapshot {
            sub,
            rev,
            total: n,
            keys: Arc::from(keys),
            window: 0..n,
            rows: Arc::from(rows),
        })),
    });
}

/// A change of one field of one Record, as a delta of subscription `sub` from `base` to the next
/// revision.
pub fn patch(
    d: &mut StageDouble,
    sub: u32,
    base: u64,
    total: u32,
    record: u64,
    name: &str,
    value: Value,
) {
    let rev = base + 1;
    let p = Patch {
        record,
        rev,
        field: field(name),
        value,
    };
    d.c.bus.push_back(Envelope {
        stamp: rev,
        body: Body::Delta(Box::new(Delta {
            sub,
            base,
            rev,
            total,
            list: SmallVec::new(),
            patches: smallvec::smallvec![p],
        })),
    });
}

/// Membership operations of subscription `sub` from `base` to `rev`.
pub fn ops(d: &mut StageDouble, sub: u32, base: u64, rev: u64, total: u32, list: Vec<ListOp>) {
    d.c.bus.push_back(Envelope {
        stamp: rev,
        body: Body::Delta(Box::new(Delta {
            sub,
            base,
            rev,
            total,
            list: list.into_iter().collect(),
            patches: SmallVec::new(),
        })),
    });
}

/// The receipt of mutation `id`: accepted, or refused with `reason`.
pub fn receipt(d: &mut StageDouble, stamp: u64, id: u64, reason: Option<&str>) {
    let result = match reason {
        None => Ok(lince_content::bus::MutationOk {
            record_rev: stamp,
            warnings: Vec::new(),
            created: None,
        }),
        Some(r) => Err(Arc::from(r)),
    };
    d.c.bus.push_back(Envelope {
        stamp,
        body: Body::Receipt(Receipt::Mutation { id, result }),
    });
}

/// Computations run while Content handles what is queued, to rest.
pub fn runs(d: &mut StageDouble) -> u64 {
    let r0 = d.c.w.rt.stats.runs;
    d.pump();
    d.c.w.rt.stats.runs - r0
}
