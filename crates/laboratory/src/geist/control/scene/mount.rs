//! A policy can turn or offset a mounted item without detaching it. The
//! chart coordinates are writable only where the native support can resolve
//! their footprint. An analytic wall supplies that surface at every revision.
use super::{Channel, Document, Property, doc};
use doc::{DocOp, Mount, Side, mount::MAX_REACH};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug)]
pub(super) enum Field {
    Attached,
    U,
    V,
    Offset,
    Turn,
    Back,
}

pub(super) fn describe(
    doc: &Document,
    m: Mount,
    prefix: &str,
    add: &mut impl FnMut(Property, Channel, bool),
) {
    let surface = doc
        .placements
        .get(&m.support)
        .is_some_and(|p| p.wall.is_some());
    let name = |field: &str| format!("{prefix}.mount.{field}");
    use Field::*;
    for (field, channel, writable) in [
        (
            U,
            Channel::real(name("u"), "m", -MAX_REACH, MAX_REACH),
            surface,
        ),
        (
            V,
            Channel::real(name("v"), "m", -MAX_REACH, MAX_REACH),
            surface,
        ),
        (
            Offset,
            Channel::real(name("offset"), "m", 0., MAX_REACH),
            true,
        ),
        (Turn, Channel::real(name("turn"), "deg", -360., 360.), true),
        (Back, Channel::boolean(name("back")), true),
        (Attached, Channel::boolean(name("attached")), false),
    ] {
        add(Property::Mount(field), channel, m.attached && writable);
    }
}

impl Field {
    pub(super) fn read(self, m: Mount) -> f64 {
        match self {
            Self::Attached => u8::from(m.attached).into(),
            Self::U => m.at[0],
            Self::V => m.at[1],
            Self::Offset => m.offset,
            Self::Turn => m.turn,
            Self::Back => u8::from(m.side == Side::Back).into(),
        }
    }

    pub(super) fn edit(self, m: &mut Mount, x: f64) -> Result<(), String> {
        if !m.attached {
            return Err("Repair this mount before controlling it".into());
        }
        match self {
            Self::U => m.at[0] = x,
            Self::V => m.at[1] = x,
            Self::Offset => m.offset = x,
            Self::Turn => m.turn = x,
            Self::Back => m.side = if x == 1. { Side::Back } else { Side::Front },
            Self::Attached => return Err("Attachment is read-only".into()),
        }
        Ok(())
    }
}

/// Validate the settled assembly, including mounts whose wall changed.
/// Only an explicitly commanded mount receives a new stored last pose.
/// Return the inverses of those updates, to roll back with the command.
pub(super) fn settle(doc: &mut Document, ops: &[DocOp]) -> Result<Vec<DocOp>, String> {
    let mut updates = Vec::new();
    let mut supports = BTreeSet::new();
    for op in ops {
        match op {
            DocOp::Mount {
                slot, to: Some(m), ..
            } => {
                supports.insert(m.support);
                let last = doc.mounted_pose(m).map_err(|e| e.to_string())?;
                if m.last != last {
                    updates.push(DocOp::Mount {
                        slot: *slot,
                        from: Some(*m),
                        to: Some(Mount { last, ..*m }),
                    });
                }
            }
            DocOp::Wall { slot, .. } => {
                supports.insert(*slot);
            }
            _ => {}
        }
    }
    for support in supports {
        let Some(wall) = &doc.placements[&support].wall else {
            continue;
        };
        let held = doc.mounted_on(support);
        if held.is_empty() {
            continue;
        }
        let surface = wall.surface(1).map_err(|e| e.to_string())?;
        for item in held {
            let mount = doc.placements[&item].mount.ok_or("Missing mount")?;
            let foot = mount.chart.point(mount.at, 0.);
            if !surface.contains(mount.face, foot) {
                return Err("The attachment would leave its face or enter an opening".into());
            }
        }
    }
    doc::apply_all(doc, &updates).map_err(|(_, e)| e.to_string())
}
