//! Which CRTC and planes drive which connector.
//!
//! Rules: built-in panels first, then the other connectors by id; a connector keeps the CRTC that
//! drives it already when that CRTC is free (no needless reroute on start or resume); otherwise
//! the lowest free CRTC its encoders can use. Each CRTC gets the primary plane that can drive it
//! (preferring the one attached to it now) and, when there is one, a cursor plane.

use super::model::{KmsSnapshot, PlaneKind, is_internal_kind};

/// The objects of one output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Assignment {
    pub connector: u32,
    pub crtc: u32,
    pub crtc_index: usize,
    pub primary: u32,
    pub cursor: Option<u32>,
}

/// The connected connectors in the order they are enabled: built-in panels first, then by id.
pub fn connector_order(snap: &KmsSnapshot) -> Vec<u32> {
    let mut ids: Vec<(bool, u32)> = snap
        .connectors
        .iter()
        .filter(|c| c.is_connected() && !c.modes.is_empty())
        .map(|c| (!is_internal_kind(c.kind), c.id))
        .collect();
    ids.sort_unstable();
    ids.into_iter().map(|(_, id)| id).collect()
}

/// Assigns objects to `connectors`, in order. `keep` are assignments of outputs that stay as they
/// are (live outputs during a hot-plug): their CRTCs and planes are not given to anyone else, and
/// a connector that appears in `keep` gets its old assignment back. A connector that cannot get a
/// CRTC and a primary plane gets `None`.
pub fn assign(
    snap: &KmsSnapshot,
    connectors: &[u32],
    keep: &[Assignment],
) -> Vec<Option<Assignment>> {
    let mut used_crtcs: Vec<u32> = keep.iter().map(|a| a.crtc).collect();
    let mut used_planes: Vec<u32> = keep
        .iter()
        .flat_map(|a| std::iter::once(a.primary).chain(a.cursor))
        .collect();
    let mut out = Vec::with_capacity(connectors.len());
    for &cid in connectors {
        if let Some(k) = keep.iter().find(|a| a.connector == cid) {
            out.push(Some(*k));
            continue;
        }
        let Some(conn) = snap.connector(cid) else {
            out.push(None);
            continue;
        };
        let possible = snap.possible_crtcs_of(conn);
        let free = |crtc_id: u32| !used_crtcs.contains(&crtc_id);
        let current = snap
            .current_crtc_of(conn)
            .and_then(|id| snap.crtc(id))
            .filter(|c| free(c.id) && possible & (1 << c.index) != 0);
        let crtc = current.or_else(|| {
            snap.crtcs
                .iter()
                .filter(|c| free(c.id) && c.index < 32 && possible & (1 << c.index) != 0)
                .min_by_key(|c| c.index)
        });
        let Some(crtc) = crtc else {
            out.push(None);
            continue;
        };
        let pick = |kind: PlaneKind, used: &[u32]| {
            let fits: Vec<_> = snap
                .planes
                .iter()
                .filter(|p| p.kind == kind && p.can_drive(crtc.index) && !used.contains(&p.id))
                .collect();
            fits.iter()
                .find(|p| p.crtc == crtc.id)
                .or_else(|| fits.first())
                .map(|p| p.id)
        };
        let Some(primary) = pick(PlaneKind::Primary, &used_planes) else {
            out.push(None);
            continue;
        };
        used_planes.push(primary);
        let cursor = pick(PlaneKind::Cursor, &used_planes);
        if let Some(c) = cursor {
            used_planes.push(c);
        }
        used_crtcs.push(crtc.id);
        out.push(Some(Assignment {
            connector: cid,
            crtc: crtc.id,
            crtc_index: crtc.index,
            primary,
            cursor,
        }));
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::kms::formats::{FormatModifiers, MOD_LINEAR, XRGB8888};
    use crate::kms::model::*;

    pub(crate) fn plane(id: u32, kind: PlaneKind, possible: u32, crtc: u32) -> Plane {
        Plane {
            id,
            kind,
            possible_crtcs: possible,
            crtc,
            fb: 0,
            formats: vec![XRGB8888],
            in_formats: vec![FormatModifiers {
                fourcc: XRGB8888,
                modifiers: vec![MOD_LINEAR],
            }],
            props: Props::default(),
        }
    }

    fn connector(
        id: u32,
        kind: u32,
        connected: bool,
        encoders: Vec<u32>,
        encoder: u32,
    ) -> Connector {
        let m = Mode {
            name: "m".into(),
            clock: 148_500,
            hdisplay: 1920,
            hsync_start: 2008,
            hsync_end: 2052,
            htotal: 2200,
            hskew: 0,
            vdisplay: 1080,
            vsync_start: 1084,
            vsync_end: 1089,
            vtotal: 1125,
            vscan: 0,
            vrefresh: 60,
            flags: 0,
            kind: MODE_TYPE_PREFERRED,
        };
        Connector {
            id,
            kind,
            kind_id: 1,
            name: Connector::name_of(kind, 1),
            connection: if connected {
                Connection::Connected
            } else {
                Connection::Disconnected
            },
            mm: [0, 0],
            modes: vec![m],
            encoders,
            encoder,
            props: Props::default(),
        }
    }

    /// Three CRTCs; an HDMI connector (id 10) and an eDP (id 20) and a DP that is unplugged.
    pub(crate) fn three_pipes() -> KmsSnapshot {
        KmsSnapshot {
            driver: "test".into(),
            caps: Caps {
                cursor_width: 64,
                cursor_height: 64,
                addfb2_modifiers: true,
                timestamp_monotonic: true,
                ..Caps::default()
            },
            crtcs: (0..3)
                .map(|i| Crtc {
                    id: 100 + i as u32,
                    index: i,
                    mode: None,
                    props: Props::default(),
                })
                .collect(),
            connectors: vec![
                connector(10, 11, true, vec![50], 0),
                connector(20, 14, true, vec![51], 51),
                connector(30, 10, false, vec![52], 0),
            ],
            encoders: vec![
                Encoder {
                    id: 50,
                    kind: 2,
                    crtc: 0,
                    possible_crtcs: 0b111,
                },
                Encoder {
                    id: 51,
                    kind: 2,
                    crtc: 101,
                    possible_crtcs: 0b111,
                },
                Encoder {
                    id: 52,
                    kind: 2,
                    crtc: 0,
                    possible_crtcs: 0b111,
                },
            ],
            planes: vec![
                plane(200, PlaneKind::Primary, 0b001, 0),
                plane(201, PlaneKind::Cursor, 0b001, 0),
                plane(210, PlaneKind::Primary, 0b010, 101),
                plane(211, PlaneKind::Cursor, 0b010, 0),
                plane(220, PlaneKind::Primary, 0b100, 0),
                plane(222, PlaneKind::Overlay, 0b111, 0),
            ],
        }
    }

    #[test]
    fn built_in_panels_come_first_and_unplugged_connectors_are_skipped() {
        assert_eq!(connector_order(&three_pipes()), vec![20, 10]);
    }

    #[test]
    fn a_connector_keeps_the_crtc_driving_it_and_others_take_the_lowest_free_one() {
        let snap = three_pipes();
        let a = assign(&snap, &connector_order(&snap), &[]);
        assert_eq!(
            a[0],
            Some(Assignment {
                connector: 20,
                crtc: 101,
                crtc_index: 1,
                primary: 210,
                cursor: Some(211)
            })
        );
        assert_eq!(
            a[1],
            Some(Assignment {
                connector: 10,
                crtc: 100,
                crtc_index: 0,
                primary: 200,
                cursor: Some(201)
            })
        );
    }

    #[test]
    fn kept_outputs_hold_their_objects_during_a_hot_plug() {
        let mut snap = three_pipes();
        let kept = Assignment {
            connector: 10,
            crtc: 100,
            crtc_index: 0,
            primary: 200,
            cursor: Some(201),
        };
        snap.connectors[2].connection = Connection::Connected;
        let a = assign(&snap, &[10, 30], &[kept]);
        assert_eq!(a[0], Some(kept));
        assert_eq!(
            a[1].map(|x| (x.crtc, x.primary, x.cursor)),
            Some((101, 210, Some(211)))
        );
    }

    #[test]
    fn a_connector_without_a_free_crtc_gets_none() {
        let mut snap = three_pipes();
        snap.crtcs.truncate(1);
        snap.planes.retain(|p| p.possible_crtcs & 1 != 0);
        let a = assign(&snap, &[20, 10], &[]);
        assert!(a[0].is_some());
        assert_eq!(a[1], None);
    }

    #[test]
    fn a_crtc_without_a_cursor_plane_still_drives_an_output() {
        let snap = three_pipes();
        let mut s = snap.clone();
        s.encoders[0].possible_crtcs = 0b100;
        let a = assign(&s, &[10], &[]);
        assert_eq!(
            a[0],
            Some(Assignment {
                connector: 10,
                crtc: 102,
                crtc_index: 2,
                primary: 220,
                cursor: None
            })
        );
    }
}
