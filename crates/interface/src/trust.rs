//! The Trust Castle (`lince-trust`) in the program (P-69's seam, as `life`): installed once
//! in Content, added from the store, and opened for something when another component asks ("trust-open":
//! a Person's or an Organ's permitted Transfer experience, a profile's claim, an Organ's owner
//! identity, sharing one piece of evidence). A Record the castle names is opened in full by its
//! uid.
//!
//! Nothing of a castle is saved but what it was opened for and has not taken up yet: its drafts
//! and results are private. Trust has no default elements; its seeding only marks a workspace as
//! seen.

use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_scene::{Content, Pid, SceneOp, Text, Value};
use lince_trust::{Kind, Opening, Trust};

use crate::adapter::rows::Interner;
use crate::adding::NewItem;
use crate::saving::Settings;

/// The saved scene's kind of a Trust Castle (`Content::Native`).
pub const CASTLE: &str = "trust.castle";
/// The workspace setting that says Trust has seen it (it has no default elements).
pub const SEEDED: &str = "trust.seeded";
/// What a castle was opened for and has not taken up yet (`Opening::to_text`).
pub const OPENING: &str = "trust.opening";
/// The longest opening kept (a signed claim document is at most 32,768 characters).
const MAX_OPENING_BYTES: usize = 1 << 17;

pub fn is_kind(kind: &str) -> bool {
    kind == CASTLE
}

pub fn is_default(_kind: &str) -> bool {
    false
}

/// Trust has no default elements: the marker alone.
pub fn seed_ops(workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    vec![SceneOp::Setting {
        pid: workspace,
        key: Text::from(SEEDED),
        value: Some(Value::Bool(true)),
    }]
}

pub fn starting_settings(_kind: &str) -> Settings {
    Vec::new()
}

/// What the program keeps of Trust in Content (`World::ext`).
pub struct Installed {
    pub trust: Trust,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("trust::Installed").finish_non_exhaustive()
    }
}

/// Installs Trust in Content and hears its events; `uids` is the adapter's map.
pub fn install(w: &mut World, uids: Arc<Mutex<Interner>>) -> Rc<Installed> {
    let installed = Rc::new(Installed {
        trust: Trust::install(w),
    });
    w.set_ext(installed.clone());
    let root = w.rt.root();
    let open = w.rt.event_name(lince_trust::OPEN);
    let open_record = w.rt.event_name(lince_trust::OPEN_RECORD);
    let record_view = w.rt.event_name(lince_records::view::OPEN_RECORD);
    w.within(root, |w| {
        w.listen(open, |w, msg| {
            if let Some(opening) = msg
                .payload
                .downcast_ref::<Arc<str>>()
                .and_then(|text| Opening::parse(text))
            {
                add(w, &opening);
            }
        });
        w.listen(open_record, move |w, msg| {
            let Some(uid) = msg.payload.downcast_ref::<Arc<str>>() else {
                return;
            };
            let record: u64 = uids.lock().unwrap_or_else(PoisonError::into_inner).id(uid);
            let root = w.rt.root();
            w.emit(root, record_view, Rc::new(record));
        });
    });
    installed
}

/// Adds a Trust Castle opened for `opening` at the centre of the view, as one user action.
fn add(w: &mut World, opening: &Opening) {
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(CASTLE),
        },
        [0.0, 0.0],
        lince_trust::SIZE,
        "Trust",
    );
    let settings = vec![(
        Text::from(OPENING),
        Value::Text(Text::from(opening.to_text().as_str())),
    )];
    crate::store::add(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings,
        }],
    );
}

fn opening(settings: &[(Text, Value)]) -> Option<Opening> {
    settings.iter().find_map(|(k, v)| match v {
        Value::Text(t) if &**k == OPENING && t.len() <= MAX_OPENING_BYTES => Opening::parse(t),
        _ => None,
    })
}

/// Declares item `item` of Trust's kind, the placement `pid` with `settings`: its builder, and
/// what it was opened for kept until it takes it up; false for another kind (or before Trust is
/// installed).
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != CASTLE {
        return false;
    }
    let Some(t) = w.ext::<Installed>() else {
        return false;
    };
    if let Some(opening) = opening(settings) {
        t.trust.open_when_built(w, item, opening);
    }
    let trust = t.trust.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_w: &mut World, item| {
            trust
                .waiting_opening(item)
                .map(|o| {
                    vec![(
                        Text::from(OPENING),
                        Value::Text(Text::from(o.to_text().as_str())),
                    )]
                })
                .unwrap_or_default()
        }),
    );
    w.add_item(item, title, t.trust.builder(Kind::Castle));
    true
}

/// Items removed: what Trust kept for them goes, and a remote job one held is forgotten.
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(t) = w.ext::<Installed>() else {
        return;
    };
    for &item in items {
        t.trust.close(w, item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_opening_is_read_from_the_saved_settings() {
        let o = Opening::Subject {
            organ: true,
            uid: "r_organ".into(),
        };
        let saved = vec![(
            Text::from(OPENING),
            Value::Text(Text::from(o.to_text().as_str())),
        )];
        assert_eq!(opening(&saved), Some(o));
        assert_eq!(opening(&[(Text::from(OPENING), Value::Int(3))]), None);
        assert_eq!(
            opening(&[(
                Text::from("other"),
                Value::Text(Text::from("subject:person:r_x"))
            )]),
            None
        );
        assert!(is_kind(CASTLE) && !is_kind("life.karma") && !is_default(CASTLE));
    }
}
