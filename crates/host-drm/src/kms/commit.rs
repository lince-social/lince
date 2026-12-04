//! Atomic commits as data (design: `04c` C4 step 11, "atomic commit { primary FB, IN_FENCE_FD,
//! FB_DAMAGE_CLIPS, cursor }"; C7 "cursor-only commit on an idle output"; C10 mode sets).
//!
//! A request is a list of (object, property, value). The builders below write the properties of
//! one output's objects by id, resolved once from the snapshot by name; the device only turns the
//! list into the ioctl. So every rule about what a commit carries is tested without a device.

use super::model::{Connector, Crtc, Plane, Props};

/// `DRM_MODE_PAGE_FLIP_EVENT`.
pub const FLAG_PAGE_FLIP_EVENT: u32 = 0x0001;
/// `DRM_MODE_ATOMIC_TEST_ONLY`.
pub const FLAG_TEST_ONLY: u32 = 0x0100;
/// `DRM_MODE_ATOMIC_NONBLOCK`.
pub const FLAG_NONBLOCK: u32 = 0x0200;
/// `DRM_MODE_ATOMIC_ALLOW_MODESET`.
pub const FLAG_ALLOW_MODESET: u32 = 0x0400;

/// `DRM_MODE_PAGE_FLIP_ASYNC`: flip at once, not at the vblank (tearing).
pub const FLAG_PAGE_FLIP_ASYNC: u32 = 0x02;

/// How a request is committed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommitFlags {
    /// Ask for a page-flip event per CRTC in the commit.
    pub event: bool,
    /// Return at once; the event says when it took effect.
    pub nonblock: bool,
    /// The commit may change modes and routing.
    pub allow_modeset: bool,
    /// Only check it.
    pub test_only: bool,
    /// Take effect at once instead of at the next vblank (`DRM_CAP_ATOMIC_ASYNC_PAGE_FLIP`): a
    /// program that accepts tearing, scanned out directly.
    pub async_flip: bool,
}

impl CommitFlags {
    /// A frame or a cursor move: non-blocking, with an event. Never blocks the Stage.
    pub const FLIP: CommitFlags = CommitFlags {
        event: true,
        nonblock: true,
        allow_modeset: false,
        test_only: false,
        async_flip: false,
    };
    /// A direct buffer's flip for a program that accepts tearing: at once, with an event.
    pub const FLIP_ASYNC: CommitFlags = CommitFlags {
        event: true,
        nonblock: true,
        allow_modeset: false,
        test_only: false,
        async_flip: true,
    };
    /// A mode set on the helper thread: blocking, with an event that gives the first vblank.
    pub const MODESET: CommitFlags = CommitFlags {
        event: true,
        nonblock: false,
        allow_modeset: true,
        test_only: false,
        async_flip: false,
    };
    /// A check of a mode set.
    pub const TEST_MODESET: CommitFlags = CommitFlags {
        event: false,
        nonblock: false,
        allow_modeset: true,
        test_only: true,
        async_flip: false,
    };

    /// The ioctl's flags. The kernel refuses an event on a test commit, so a test drops it.
    pub fn bits(self) -> u32 {
        let mut b = 0;
        if self.event && !self.test_only {
            b |= FLAG_PAGE_FLIP_EVENT;
        }
        if self.test_only {
            b |= FLAG_TEST_ONLY;
        }
        if self.nonblock {
            b |= FLAG_NONBLOCK;
        }
        if self.allow_modeset {
            b |= FLAG_ALLOW_MODESET;
        }
        if self.async_flip && !self.test_only {
            b |= FLAG_PAGE_FLIP_ASYNC;
        }
        b
    }
}

/// A property a commit needs is missing on an object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingProp {
    pub object: u32,
    pub name: &'static str,
}

impl std::fmt::Display for MissingProp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "object {} has no property {}", self.object, self.name)
    }
}

fn need(props: &Props, object: u32, name: &'static str) -> Result<u32, MissingProp> {
    props.id(name).ok_or(MissingProp { object, name })
}

/// Property ids of a plane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaneProps {
    pub id: u32,
    pub fb_id: u32,
    pub crtc_id: u32,
    pub src: [u32; 4],
    pub crtc_rect: [u32; 4],
    pub in_fence_fd: Option<u32>,
    pub fb_damage_clips: Option<u32>,
    /// `rotation` and the value of "rotate-0".
    pub rotation: Option<(u32, u64)>,
    /// `alpha` (opaque is 0xffff).
    pub alpha: Option<u32>,
    /// `pixel blend mode` and the value of "Pre-multiplied".
    pub blend: Option<(u32, u64)>,
    /// The value of "None" of `pixel blend mode`: the plane ignores its buffer's alpha (H-25).
    pub blend_none: Option<u64>,
}

impl PlaneProps {
    pub fn resolve(p: &Plane) -> Result<PlaneProps, MissingProp> {
        let n = |name: &'static str| need(&p.props, p.id, name);
        Ok(PlaneProps {
            id: p.id,
            fb_id: n("FB_ID")?,
            crtc_id: n("CRTC_ID")?,
            src: [n("SRC_X")?, n("SRC_Y")?, n("SRC_W")?, n("SRC_H")?],
            crtc_rect: [n("CRTC_X")?, n("CRTC_Y")?, n("CRTC_W")?, n("CRTC_H")?],
            in_fence_fd: p.props.id("IN_FENCE_FD"),
            fb_damage_clips: p.props.id("FB_DAMAGE_CLIPS"),
            rotation: p
                .props
                .id("rotation")
                .zip(p.props.enum_value("rotation", "rotate-0")),
            alpha: p.props.id("alpha"),
            blend: p
                .props
                .id("pixel blend mode")
                .zip(p.props.enum_value("pixel blend mode", "Pre-multiplied")),
            blend_none: p.props.enum_value("pixel blend mode", "None"),
        })
    }

    /// The plane can show a buffer with its alpha channel ignored (`pixel blend mode` "None").
    pub fn ignores_alpha(&self) -> bool {
        self.blend.is_some() && self.blend_none.is_some()
    }
}

/// Property ids of the objects of one output, resolved once from the snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputProps {
    pub connector: u32,
    pub conn_crtc_id: u32,
    /// `link-status` and the value of "Good": set back to good on every mode set.
    pub conn_link_status: Option<(u32, u64)>,
    pub crtc: u32,
    pub crtc_mode_id: u32,
    pub crtc_active: u32,
    pub crtc_vrr_enabled: Option<u32>,
    /// Colour management left by a previous master is cleared on every mode set (C10: "re-apply
    /// … gamma and colour properties").
    pub crtc_gamma_lut: Option<u32>,
    pub crtc_degamma_lut: Option<u32>,
    pub crtc_ctm: Option<u32>,
    pub primary: PlaneProps,
    pub cursor: Option<PlaneProps>,
}

impl OutputProps {
    pub fn resolve(
        conn: &Connector,
        crtc: &Crtc,
        primary: &Plane,
        cursor: Option<&Plane>,
    ) -> Result<OutputProps, MissingProp> {
        Ok(OutputProps {
            connector: conn.id,
            conn_crtc_id: need(&conn.props, conn.id, "CRTC_ID")?,
            conn_link_status: conn
                .props
                .id("link-status")
                .zip(conn.props.enum_value("link-status", "Good")),
            crtc: crtc.id,
            crtc_mode_id: need(&crtc.props, crtc.id, "MODE_ID")?,
            crtc_active: need(&crtc.props, crtc.id, "ACTIVE")?,
            crtc_vrr_enabled: crtc.props.id("VRR_ENABLED"),
            crtc_gamma_lut: crtc.props.id("GAMMA_LUT"),
            crtc_degamma_lut: crtc.props.id("DEGAMMA_LUT"),
            crtc_ctm: crtc.props.id("CTM"),
            primary: PlaneProps::resolve(primary)?,
            cursor: cursor.and_then(|c| PlaneProps::resolve(c).ok()),
        })
    }
}

/// Where the cursor plane goes in a commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorPlane {
    /// Show `fb` (`size` px) with its top-left corner at `pos` (device px; may be negative).
    Show {
        fb: u32,
        pos: [i32; 2],
        size: [u32; 2],
    },
    Hide,
}

/// One atomic request: (object, property, value), each pair at most once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AtomicRequest {
    entries: Vec<(u32, u32, u64)>,
}

/// A request in the ioctl's layout: objects sorted, each with its count of properties.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IoctlArrays {
    pub objects: Vec<u32>,
    pub counts: Vec<u32>,
    pub props: Vec<u32>,
    pub values: Vec<u64>,
}

/// A signed property value (CRTC_X, CRTC_Y): the kernel reads the 64 bits as `i64`.
fn signed(v: i32) -> u64 {
    i64::from(v) as u64
}

impl AtomicRequest {
    pub fn new() -> AtomicRequest {
        AtomicRequest::default()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Sets a property; a later value for the same pair replaces the earlier one.
    pub fn set(&mut self, object: u32, prop: u32, value: u64) {
        match self
            .entries
            .iter_mut()
            .find(|(o, p, _)| *o == object && *p == prop)
        {
            Some(e) => e.2 = value,
            None => self.entries.push((object, prop, value)),
        }
    }

    pub fn get(&self, object: u32, prop: u32) -> Option<u64> {
        self.entries
            .iter()
            .find(|(o, p, _)| *o == object && *p == prop)
            .map(|e| e.2)
    }

    pub fn entries(&self) -> &[(u32, u32, u64)] {
        &self.entries
    }

    /// Whether the request touches `object` at all.
    pub fn touches(&self, object: u32) -> bool {
        self.entries.iter().any(|(o, _, _)| *o == object)
    }

    /// Adds every entry of `other` (a later value wins).
    pub fn merge(&mut self, other: &AtomicRequest) {
        for &(o, p, v) in &other.entries {
            self.set(o, p, v);
        }
    }

    /// The ioctl's arrays.
    pub fn arrays(&self) -> IoctlArrays {
        let mut sorted = self.entries.clone();
        sorted.sort_unstable_by_key(|&(o, p, _)| (o, p));
        let mut a = IoctlArrays::default();
        for (o, p, v) in sorted {
            if a.objects.last() != Some(&o) {
                a.objects.push(o);
                a.counts.push(0);
            }
            if let Some(c) = a.counts.last_mut() {
                *c += 1;
            }
            a.props.push(p);
            a.values.push(v);
        }
        a
    }

    /// Shows `fb` (`size`) on `plane` over the whole of `crtc`, unscaled.
    pub fn plane_show(&mut self, plane: &PlaneProps, crtc: u32, fb: u32, size: (u32, u32)) {
        let (w, h) = size;
        self.set(plane.id, plane.fb_id, u64::from(fb));
        self.set(plane.id, plane.crtc_id, u64::from(crtc));
        for (prop, v) in plane
            .src
            .iter()
            .zip([0, 0, u64::from(w) << 16, u64::from(h) << 16])
        {
            self.set(plane.id, *prop, v);
        }
        for (prop, v) in plane
            .crtc_rect
            .iter()
            .zip([0, 0, u64::from(w), u64::from(h)])
        {
            self.set(plane.id, *prop, v);
        }
    }

    /// Shows `src` (buffer px: x, y, w, h) of `fb` on `plane` at `dst` (CRTC px: x, y, w, h),
    /// scaled when the sizes differ.
    pub fn plane_rect(
        &mut self,
        plane: &PlaneProps,
        crtc: u32,
        fb: u32,
        src: [u32; 4],
        dst: [i32; 4],
    ) {
        self.set(plane.id, plane.fb_id, u64::from(fb));
        self.set(plane.id, plane.crtc_id, u64::from(crtc));
        for (prop, v) in plane.src.iter().zip(src.map(|x| u64::from(x) << 16)) {
            self.set(plane.id, *prop, v);
        }
        for (prop, v) in plane.crtc_rect.iter().zip([
            signed(dst[0]),
            signed(dst[1]),
            dst[2].max(0) as u64,
            dst[3].max(0) as u64,
        ]) {
            self.set(plane.id, *prop, v);
        }
    }

    /// The part of its framebuffer a plane shows (`src`: x, y, w, h in buffer px), alone: the
    /// framebuffer and the rectangle on the CRTC stay as the plane has them, so a part smaller
    /// than that rectangle is shown enlarged by the display hardware (H-27, magnification).
    pub fn plane_source(&mut self, plane: &PlaneProps, src: [u32; 4]) {
        for (prop, v) in plane.src.iter().zip(src.map(|x| u64::from(x) << 16)) {
            self.set(plane.id, *prop, v);
        }
    }

    /// How a plane mixes the buffer it shows with what lies below (H-25): an opaque buffer's alpha
    /// is ignored ("None": an ARGB buffer with an opaque region shows as XRGB would, whatever its
    /// alpha holds), a translucent one is blended pre-multiplied (Wayland's buffers are). Nothing
    /// on a plane without the property, which blends pre-multiplied.
    pub fn plane_blend(&mut self, plane: &PlaneProps, opaque: bool) {
        if let Some((prop, premultiplied)) = plane.blend {
            self.set(
                plane.id,
                prop,
                match (opaque, plane.blend_none) {
                    (true, Some(none)) => none,
                    _ => premultiplied,
                },
            );
        }
    }

    /// Detaches a plane.
    pub fn plane_off(&mut self, plane_id: u32, fb_prop: u32, crtc_prop: u32) {
        self.set(plane_id, fb_prop, 0);
        self.set(plane_id, crtc_prop, 0);
    }

    /// The full state of an enabled output: routing, mode, active, VRR, cleared colour
    /// management, the primary plane over the whole mode with a reset rotation, alpha and blend.
    /// The cursor plane is left to [`AtomicRequest::cursor`]. Commit with `allow_modeset`.
    pub fn enable_output(
        &mut self,
        o: &OutputProps,
        mode_blob: u32,
        fb: u32,
        size: (u32, u32),
        vrr: bool,
    ) {
        self.set(o.connector, o.conn_crtc_id, u64::from(o.crtc));
        if let Some((prop, good)) = o.conn_link_status {
            self.set(o.connector, prop, good);
        }
        self.set(o.crtc, o.crtc_mode_id, u64::from(mode_blob));
        self.set(o.crtc, o.crtc_active, 1);
        if let Some(p) = o.crtc_vrr_enabled {
            self.set(o.crtc, p, u64::from(vrr));
        }
        for p in [o.crtc_gamma_lut, o.crtc_degamma_lut, o.crtc_ctm]
            .into_iter()
            .flatten()
        {
            self.set(o.crtc, p, 0);
        }
        let pp = &o.primary;
        self.plane_show(pp, o.crtc, fb, size);
        if let Some((prop, rotate0)) = pp.rotation {
            self.set(pp.id, prop, rotate0);
        }
        if let Some(prop) = pp.alpha {
            self.set(pp.id, prop, 0xffff);
        }
        if let Some((prop, premul)) = pp.blend {
            self.set(pp.id, prop, premul);
        }
        if let Some(prop) = pp.fb_damage_clips {
            self.set(pp.id, prop, 0);
        }
    }

    /// Turns an output off: no route, no mode, its planes detached. Commit with `allow_modeset`.
    pub fn disable_output(&mut self, o: &OutputProps) {
        self.set(o.connector, o.conn_crtc_id, 0);
        self.set(o.crtc, o.crtc_active, 0);
        self.set(o.crtc, o.crtc_mode_id, 0);
        if let Some(p) = o.crtc_vrr_enabled {
            self.set(o.crtc, p, 0);
        }
        self.plane_off(o.primary.id, o.primary.fb_id, o.primary.crtc_id);
        if let Some(c) = &o.cursor {
            self.plane_off(c.id, c.fb_id, c.crtc_id);
        }
    }

    /// A frame: the new framebuffer on the primary plane, the render-finished fence as
    /// `IN_FENCE_FD` (the kernel waits for it; the Stage never does) and the damage clips blob
    /// (0 or absent: everything changed).
    pub fn flip(
        &mut self,
        o: &OutputProps,
        fb: u32,
        in_fence: Option<i32>,
        damage_blob: Option<u32>,
    ) {
        let pp = &o.primary;
        self.set(pp.id, pp.fb_id, u64::from(fb));
        if let (Some(prop), Some(fd)) = (pp.in_fence_fd, in_fence) {
            self.set(pp.id, prop, fd as u64);
        }
        if let Some(prop) = pp.fb_damage_clips {
            self.set(pp.id, prop, u64::from(damage_blob.unwrap_or(0)));
        }
    }

    /// The cursor plane: shown at a position, or hidden. Nothing when the output has no cursor
    /// plane.
    pub fn cursor(&mut self, o: &OutputProps, c: CursorPlane) {
        let Some(cp) = &o.cursor else {
            return;
        };
        match c {
            CursorPlane::Show { fb, pos, size } => {
                self.set(cp.id, cp.fb_id, u64::from(fb));
                self.set(cp.id, cp.crtc_id, u64::from(o.crtc));
                for (prop, v) in
                    cp.src
                        .iter()
                        .zip([0, 0, u64::from(size[0]) << 16, u64::from(size[1]) << 16])
                {
                    self.set(cp.id, *prop, v);
                }
                for (prop, v) in cp.crtc_rect.iter().zip([
                    signed(pos[0]),
                    signed(pos[1]),
                    u64::from(size[0]),
                    u64::from(size[1]),
                ]) {
                    self.set(cp.id, *prop, v);
                }
            }
            CursorPlane::Hide => self.plane_off(cp.id, cp.fb_id, cp.crtc_id),
        }
    }
}

/// The payload of an `FB_DAMAGE_CLIPS` blob: `struct drm_mode_rect { i32 x1, y1, x2, y2 }` per
/// rectangle, in framebuffer coordinates, clipped to the framebuffer. Empty rectangles are left
/// out; `None` when nothing is left (the commit then says "everything").
pub fn damage_clips(rects: &[[i32; 4]], size: (u32, u32)) -> Option<Vec<u8>> {
    let (w, h) = (size.0 as i32, size.1 as i32);
    let mut b = Vec::with_capacity(rects.len() * 16);
    for r in rects {
        let (x1, y1, x2, y2) = (
            r[0].clamp(0, w),
            r[1].clamp(0, h),
            r[2].clamp(0, w),
            r[3].clamp(0, h),
        );
        if x2 <= x1 || y2 <= y1 {
            continue;
        }
        for v in [x1, y1, x2, y2] {
            b.extend_from_slice(&v.to_ne_bytes());
        }
    }
    (!b.is_empty()).then_some(b)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::kms::model::{Connection, Mode, Prop, PropKind};

    fn prop(id: u32, name: &str) -> Prop {
        Prop {
            id,
            name: name.into(),
            value: 0,
            kind: PropKind::Range {
                min: 0,
                max: u64::MAX,
            },
            immutable: false,
            atomic: false,
        }
    }

    pub(crate) fn plane_props(base: u32, extras: bool) -> Props {
        let mut v: Vec<Prop> = [
            "FB_ID", "CRTC_ID", "SRC_X", "SRC_Y", "SRC_W", "SRC_H", "CRTC_X", "CRTC_Y", "CRTC_W",
            "CRTC_H",
        ]
        .iter()
        .enumerate()
        .map(|(i, n)| prop(base + i as u32, n))
        .collect();
        if extras {
            v.push(prop(base + 20, "IN_FENCE_FD"));
            v.push(prop(base + 21, "FB_DAMAGE_CLIPS"));
            v.push(Prop {
                id: base + 22,
                name: "rotation".into(),
                value: 1,
                kind: PropKind::Bitmask(vec![("rotate-0".into(), 0), ("rotate-90".into(), 1)]),
                immutable: false,
                atomic: false,
            });
            v.push(prop(base + 23, "alpha"));
            v.push(Prop {
                id: base + 24,
                name: "pixel blend mode".into(),
                value: 0,
                kind: PropKind::Enum(vec![
                    ("None".into(), 2),
                    ("Pre-multiplied".into(), 0),
                    ("Coverage".into(), 1),
                ]),
                immutable: false,
                atomic: false,
            });
        }
        Props(v)
    }

    /// An output whose objects carry every property the builders know.
    pub(crate) fn output_props() -> OutputProps {
        let conn = Connector {
            id: 10,
            kind: 11,
            kind_id: 1,
            name: "HDMI-A-1".into(),
            connection: Connection::Connected,
            mm: [0, 0],
            modes: Vec::<Mode>::new(),
            encoders: vec![],
            encoder: 0,
            props: Props(vec![
                prop(1000, "CRTC_ID"),
                Prop {
                    id: 1001,
                    name: "link-status".into(),
                    value: 0,
                    kind: PropKind::Enum(vec![("Good".into(), 0), ("Bad".into(), 1)]),
                    immutable: false,
                    atomic: false,
                },
            ]),
        };
        let crtc = Crtc {
            id: 100,
            index: 0,
            mode: None,
            props: Props(vec![
                prop(2000, "MODE_ID"),
                prop(2001, "ACTIVE"),
                prop(2002, "VRR_ENABLED"),
                prop(2003, "GAMMA_LUT"),
                prop(2004, "DEGAMMA_LUT"),
                prop(2005, "CTM"),
            ]),
        };
        let mut primary =
            crate::kms::assign::tests::plane(200, crate::kms::model::PlaneKind::Primary, 1, 0);
        primary.props = plane_props(3000, true);
        let mut cursor =
            crate::kms::assign::tests::plane(201, crate::kms::model::PlaneKind::Cursor, 1, 0);
        cursor.props = plane_props(4000, false);
        OutputProps::resolve(&conn, &crtc, &primary, Some(&cursor)).expect("resolves")
    }

    #[test]
    fn flags_follow_the_kernels_rules() {
        assert_eq!(
            CommitFlags::FLIP.bits(),
            FLAG_PAGE_FLIP_EVENT | FLAG_NONBLOCK
        );
        assert_eq!(
            CommitFlags::MODESET.bits(),
            FLAG_PAGE_FLIP_EVENT | FLAG_ALLOW_MODESET
        );
        assert_eq!(
            CommitFlags {
                event: true,
                ..CommitFlags::TEST_MODESET
            }
            .bits(),
            FLAG_TEST_ONLY | FLAG_ALLOW_MODESET
        );
        assert_eq!(
            CommitFlags::FLIP_ASYNC.bits(),
            FLAG_PAGE_FLIP_EVENT | FLAG_NONBLOCK | FLAG_PAGE_FLIP_ASYNC
        );
    }

    #[test]
    fn a_frame_carries_the_framebuffer_the_fence_and_the_damage_clips_and_nothing_else() {
        let o = output_props();
        let mut r = AtomicRequest::new();
        r.flip(&o, 77, Some(42), Some(9));
        assert_eq!(r.get(200, 3000), Some(77), "FB_ID");
        assert_eq!(r.get(200, 3020), Some(42), "IN_FENCE_FD");
        assert_eq!(r.get(200, 3021), Some(9), "FB_DAMAGE_CLIPS");
        assert_eq!(
            r.len(),
            3,
            "a flip changes no routing, mode or plane geometry"
        );
        assert!(!r.touches(o.crtc) && !r.touches(o.connector));
    }

    #[test]
    fn a_frame_without_a_fence_or_damage_says_so() {
        let o = output_props();
        let mut r = AtomicRequest::new();
        r.flip(&o, 78, None, None);
        assert_eq!(
            r.get(200, 3020),
            None,
            "no IN_FENCE_FD: the buffer is complete"
        );
        assert_eq!(r.get(200, 3021), Some(0), "damage 0: everything changed");
    }

    #[test]
    fn enabling_an_output_sets_routing_mode_and_the_whole_primary_plane() {
        let o = output_props();
        let mut r = AtomicRequest::new();
        r.enable_output(&o, 555, 77, (1920, 1080), true);
        assert_eq!(r.get(10, 1000), Some(100), "connector routed to the CRTC");
        assert_eq!(r.get(10, 1001), Some(0), "link status good");
        assert_eq!(r.get(100, 2000), Some(555), "MODE_ID");
        assert_eq!(r.get(100, 2001), Some(1), "ACTIVE");
        assert_eq!(r.get(100, 2002), Some(1), "VRR_ENABLED");
        for p in [2003, 2004, 2005] {
            assert_eq!(r.get(100, p), Some(0), "colour management cleared");
        }
        assert_eq!(r.get(200, 3000), Some(77));
        assert_eq!(r.get(200, 3001), Some(100));
        assert_eq!(r.get(200, 3004), Some(1920 << 16), "SRC_W in 16.16");
        assert_eq!(r.get(200, 3005), Some(1080 << 16));
        assert_eq!(r.get(200, 3008), Some(1920), "CRTC_W");
        assert_eq!(r.get(200, 3009), Some(1080));
        assert_eq!(r.get(200, 3022), Some(1), "rotate-0");
        assert_eq!(r.get(200, 3023), Some(0xffff), "opaque");
        assert_eq!(r.get(200, 3024), Some(0), "premultiplied");
    }

    #[test]
    fn disabling_an_output_detaches_everything() {
        let o = output_props();
        let mut r = AtomicRequest::new();
        r.disable_output(&o);
        assert_eq!(r.get(10, 1000), Some(0));
        assert_eq!(r.get(100, 2001), Some(0));
        assert_eq!(r.get(100, 2000), Some(0));
        assert_eq!(r.get(200, 3000), Some(0));
        assert_eq!(r.get(201, 4001), Some(0), "cursor plane off too");
    }

    #[test]
    fn the_cursor_plane_takes_signed_positions_and_hides() {
        let o = output_props();
        let mut r = AtomicRequest::new();
        r.cursor(
            &o,
            CursorPlane::Show {
                fb: 5,
                pos: [-3, 700],
                size: [64, 64],
            },
        );
        assert_eq!(r.get(201, 4000), Some(5));
        assert_eq!(r.get(201, 4001), Some(100));
        assert_eq!(
            r.get(201, 4006),
            Some((-3i64) as u64),
            "CRTC_X may be negative"
        );
        assert_eq!(r.get(201, 4007), Some(700));
        assert_eq!(r.get(201, 4004), Some(64 << 16));
        let mut h = AtomicRequest::new();
        h.cursor(&o, CursorPlane::Hide);
        assert_eq!(h.entries(), &[(201, 4000, 0), (201, 4001, 0)]);
    }

    #[test]
    fn the_ioctl_layout_groups_properties_by_sorted_object() {
        let mut r = AtomicRequest::new();
        r.set(30, 2, 7);
        r.set(10, 5, 1);
        r.set(30, 1, 8);
        r.set(10, 5, 2);
        let a = r.arrays();
        assert_eq!(a.objects, vec![10, 30]);
        assert_eq!(a.counts, vec![1, 2]);
        assert_eq!(a.props, vec![5, 1, 2]);
        assert_eq!(a.values, vec![2, 8, 7]);
    }

    #[test]
    fn damage_clips_are_clipped_and_empty_ones_dropped() {
        let b = damage_clips(
            &[
                [10, 20, 110, 70],
                [-5, -5, 5, 5],
                [50, 50, 50, 90],
                [1900, 1000, 2000, 1200],
            ],
            (1920, 1080),
        )
        .expect("some");
        let v: Vec<i32> = b
            .chunks(4)
            .map(|c| i32::from_ne_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        assert_eq!(v, vec![10, 20, 110, 70, 0, 0, 5, 5, 1900, 1000, 1920, 1080]);
        assert_eq!(damage_clips(&[[5, 5, 5, 9]], (100, 100)), None);
    }

    #[test]
    fn missing_required_properties_are_named() {
        let mut p =
            crate::kms::assign::tests::plane(9, crate::kms::model::PlaneKind::Primary, 1, 0);
        p.props = Props(vec![prop(1, "FB_ID")]);
        assert_eq!(
            PlaneProps::resolve(&p),
            Err(MissingProp {
                object: 9,
                name: "CRTC_ID"
            })
        );
    }
}
