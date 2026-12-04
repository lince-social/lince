//! What every Life test shares: a headless Content over the stage double, the Program's field
//! catalogue, a fake wall clock, and helpers that feed the store as the backend would.

#![allow(
    dead_code,
    reason = "each test binary uses a different part of the helpers"
)]

use lince_content::bus::{
    Body, Delta, Envelope, FieldCatalogue, ListOp, Patch, Receipt, Row, Snapshot, Value,
};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::text::face_from_bytes;
use lince_life::Life;
use smallvec::SmallVec;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

/// The Record fields, numbered as the Program numbers them (`crates/interface/src/fields.rs`), and the
/// Life components' own row fields (`lince_life::FIELDS`) numbered after them.
pub fn fields() -> Vec<(String, u32)> {
    let mut v: Vec<(String, u32)> = [
        "head",
        "body",
        "quantity",
        "kind",
        "slug",
        "concept",
        "unit",
        "place",
        "organ",
        "start_date",
        "due_date",
        "created_at",
        "updated_at",
        "revision",
        "assertions",
        "links",
        "extension",
        "origin",
        "source_record",
        "name",
    ]
    .iter()
    .enumerate()
    .map(|(i, n)| (n.to_string(), i as u32 + 1))
    .collect();
    for (i, n) in lince_life::FIELDS.iter().enumerate() {
        if !v.iter().any(|(m, _)| m == n) {
            v.push((n.to_string(), 100 + i as u32));
        }
    }
    v
}

pub fn catalogue() -> FieldCatalogue {
    let f = fields();
    let pairs: Vec<(&str, u32)> = f.iter().map(|(n, i)| (n.as_str(), *i)).collect();
    FieldCatalogue::new(&pairs)
}

pub fn field(name: &str) -> u32 {
    fields()
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, id)| id)
        .unwrap_or_else(|| panic!("a known field: {name}"))
}

/// A fake wall clock: milliseconds since the Unix epoch, moved by the test.
#[derive(Clone)]
pub struct FakeClock(pub Rc<Cell<i64>>);

impl FakeClock {
    pub fn set(&self, ms: i64) {
        self.0.set(ms);
    }
    pub fn advance(&self, ms: i64) {
        self.0.set(self.0.get() + ms);
    }
    pub fn now(&self) -> i64 {
        self.0.get()
    }
}

/// 2026-11-27 10:00:00 UTC.
pub const T0: i64 = 1_795_773_600_000;

/// The fake monotonic clock, ns, when the fake wall clock reads `wall_ms`.
pub fn mono_ns(wall_ms: i64) -> u64 {
    (wall_ms - T0 + 3_600_000) as u64 * 1_000_000
}

/// A stage double over one 1920 × 1080 output, with the catalogue and the components installed, and a
/// fake clock at [`T0`].
pub fn setup() -> (StageDouble, Life, FakeClock) {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato loads"));
    let (c, block) = headless_content(Arc::new(db)).expect("headless content");
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    d.w().schema = catalogue();
    let life = Life::install(d.w());
    let clock = FakeClock(Rc::new(Cell::new(T0)));
    let c2 = clock.clone();
    life.clock().set_source(Rc::new(move || c2.now()));
    let c3 = clock.clone();
    life.clock().set_mono(Rc::new(move |_| mono_ns(c3.now())));
    (d, life, clock)
}

/// Moves the fake clock by `ms` and runs the Content timers that are due by then, then Content to
/// rest.
pub fn pass(d: &mut StageDouble, clock: &FakeClock, ms: i64) {
    clock.advance(ms);
    d.w().run_timers(u64::MAX);
    d.pump();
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
