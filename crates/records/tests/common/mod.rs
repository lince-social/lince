//! What every Record component test shares: a headless Content over the stage double, the Program's
//! field catalogue, and helpers that feed the store as the backend would.

#![allow(
    dead_code,
    reason = "each test binary uses a different part of the helpers"
)]

use lince_content::bus::{
    Body, Delta, Envelope, FieldCatalogue, ListOp, Patch, Receipt, Request, Row, Snapshot, Value,
};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::text::face_from_bytes;
use lince_records::Records;
use smallvec::SmallVec;
use std::sync::Arc;

pub const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

/// The Program's field numbering (`crates/interface/src/fields.rs`): its Record fields, the Record
/// components' fields (63–79) and Life's work fields (80–99), which the Record view reads by name.
pub const FIELDS: [(&str, u32); 25] = [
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
    ("name", 29),
    ("assignees", 63),
    ("schema", 64),
    ("schema_values", 65),
    ("estimate_min", 80),
    ("spent_seconds", 81),
    ("running_since", 82),
    ("work_logs", 83),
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

/// A stage double over one 1920 × 1080 output, with the catalogue and the Record components installed.
pub fn setup() -> (StageDouble, Records) {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato loads"));
    let (c, block) = headless_content(Arc::new(db)).expect("headless content");
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    d.w().schema = catalogue();
    let r = Records::install(d.w());
    (d, r)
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

pub fn text(s: &str) -> Value {
    Value::Text(s.into())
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

/// The backend closed subscription `sub`.
pub fn closed(d: &mut StageDouble, stamp: u64, sub: u32, reason: &str) {
    d.c.bus.push_back(Envelope {
        stamp,
        body: Body::Closed {
            sub,
            reason: Arc::from(reason),
        },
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

/// The field writes sent so far: (mutation, Record, field name, value).
pub fn mutations(d: &StageDouble) -> Vec<(u64, u64, String, Value)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| match r {
            Request::Mutate {
                id,
                record,
                field: f,
                value,
                ..
            } => Some((
                *id,
                *record,
                FIELDS
                    .iter()
                    .find(|(_, i)| i == f)
                    .map_or_else(|| f.to_string(), |(n, _)| n.to_string()),
                value.clone(),
            )),
            _ => None,
        })
        .collect()
}

/// The subscriptions sent so far: (sub, query).
pub fn subscriptions(d: &StageDouble) -> Vec<(u32, String)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| {
            if let Request::Subscribe { sub, query, .. } = r {
                Some((*sub, query.to_string()))
            } else {
                None
            }
        })
        .collect()
}

/// Computations run while Content handles what is queued, to rest.
pub fn runs(d: &mut StageDouble) -> u64 {
    let r0 = d.c.w.rt.stats.runs;
    d.pump();
    d.c.w.rt.stats.runs - r0
}

/// The text a field holds.
pub fn field_text(d: &StageDouble, role: lince_content::rows::Role, name: &str) -> Option<String> {
    let n = d.find(role, name)?;
    d.c.w.field_text(n).map(str::to_string)
}

/// The text a label shows.
pub fn label_text(d: &StageDouble, name: &str) -> Option<String> {
    let n = d.find(lince_content::rows::Role::Label, name)?;
    d.c.w.text_of(n).map(|t| t.to_string())
}

/// Places `item` at `r` (x, y, w, h), keeping what the Stage already holds for it (its nodes,
/// chunks and hit maps may arrive before its placement), as the controls' rig does.
pub fn put(d: &mut StageDouble, item: u32, r: [f32; 4]) {
    use lince_content::vocab::Lod;
    let known = d.items.get(&item).map(|i| (i.size, i.serial));
    match known {
        Some((size, serial)) => {
            if let Some(it) = d.items.get_mut(&item) {
                it.pos = [r[0], r[1]];
                it.level = Lod::Live;
            }
            if size != [r[2], r[3]] {
                if let Some(it) = d.items.get_mut(&item) {
                    it.size = [r[2], r[3]];
                    it.serial = serial + 1;
                }
                d.send(lince_wire::UiEvent::Configure {
                    item,
                    size_serial: serial + 1,
                    size: [r[2], r[3]],
                    px_per_logical: 1.0,
                });
            }
            d.demand(item, Lod::Live);
        }
        None => d.place(item, [r[0], r[1]], [r[2], r[3]], Lod::Live),
    }
}

/// Runs Content to rest, placing and hiding popups as the Stage does (`place_popup`); the
/// keyboard goes to an opened popup and back to `home` when one closes.
pub fn pump_popups(d: &mut StageDouble, home: u32) {
    use lince_content::vocab::Lod;
    for _ in 0..16 {
        d.pump();
        let shell: Vec<lince_wire::ShellRequest> = std::mem::take(&mut d.shell);
        if shell.is_empty() {
            break;
        }
        let out = [0.0, 0.0, d.output[0], d.output[1]];
        for r in shell {
            match r {
                lince_wire::ShellRequest::Popup {
                    popup,
                    anchor,
                    slot,
                    rect,
                    size,
                    side,
                    ..
                } => {
                    let pos = d.items.get(&anchor).map_or([0.0, 0.0], |i| i.pos);
                    let o = d.node_origin(anchor, slot);
                    let screen = [
                        pos[0] + o[0] + rect[0],
                        pos[1] + o[1] + rect[1],
                        rect[2],
                        rect[3],
                    ];
                    let p = lince_controls::screen::place_popup(screen, size, out, side);
                    put(d, popup, p);
                    d.focus = Some(popup);
                }
                lince_wire::ShellRequest::ClosePopup { popup } => {
                    d.items.remove(&popup);
                    d.demand(popup, Lod::Hidden);
                    d.focus = Some(home);
                }
                _ => {}
            }
        }
    }
}
