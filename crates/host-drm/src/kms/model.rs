//! The KMS resources of one device as plain data: what the probe reads and every rule of the
//! host works on. Nothing here touches a device, so the rules are tested on recorded snapshots
//! (the reference laptop's is a fixture) and on hand-made ones.

use super::formats::FormatModifiers;
use serde::{Deserialize, Serialize};

/// `DRM_MODE_TYPE_PREFERRED`.
pub const MODE_TYPE_PREFERRED: u32 = 1 << 3;
/// `DRM_MODE_FLAG_INTERLACE`.
pub const MODE_FLAG_INTERLACE: u32 = 1 << 4;
/// `DRM_MODE_FLAG_DBLSCAN`.
pub const MODE_FLAG_DBLSCAN: u32 = 1 << 5;

/// What kind of value a property holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PropKind {
    Range {
        min: u64,
        max: u64,
    },
    SignedRange {
        min: i64,
        max: i64,
    },
    /// Named values.
    Enum(Vec<(String, u64)>),
    /// Named bit indices.
    Bitmask(Vec<(String, u64)>),
    Blob,
    Object,
    Unknown,
}

/// One property of an object, with its value when the snapshot was taken.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prop {
    pub id: u32,
    pub name: String,
    pub value: u64,
    pub kind: PropKind,
    pub immutable: bool,
    pub atomic: bool,
}

/// The properties of one object.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Props(pub Vec<Prop>);

impl Props {
    pub fn get(&self, name: &str) -> Option<&Prop> {
        self.0.iter().find(|p| p.name == name)
    }

    /// The property id of `name`.
    pub fn id(&self, name: &str) -> Option<u32> {
        self.get(name).map(|p| p.id)
    }

    /// The value of `name` when the snapshot was taken.
    pub fn value(&self, name: &str) -> Option<u64> {
        self.get(name).map(|p| p.value)
    }

    /// The raw value that selects `entry` of an enum property, or the bit of a bitmask property
    /// (`1 << index`).
    pub fn enum_value(&self, name: &str, entry: &str) -> Option<u64> {
        match &self.get(name)?.kind {
            PropKind::Enum(e) => e.iter().find(|(n, _)| n == entry).map(|(_, v)| *v),
            PropKind::Bitmask(e) => e.iter().find(|(n, _)| n == entry).map(|(_, v)| 1u64 << v),
            _ => None,
        }
    }
}

/// A display mode (`struct drm_mode_modeinfo`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mode {
    pub name: String,
    /// Pixel clock in kHz.
    pub clock: u32,
    pub hdisplay: u16,
    pub hsync_start: u16,
    pub hsync_end: u16,
    pub htotal: u16,
    pub hskew: u16,
    pub vdisplay: u16,
    pub vsync_start: u16,
    pub vsync_end: u16,
    pub vtotal: u16,
    pub vscan: u16,
    /// Rounded refresh rate the kernel reports, in Hz.
    pub vrefresh: u32,
    pub flags: u32,
    /// `DRM_MODE_TYPE_*` bits.
    pub kind: u32,
}

impl Mode {
    /// Size of `struct drm_mode_modeinfo`, the payload of a `MODE_ID` blob.
    pub const BLOB_LEN: usize = 68;

    pub fn is_preferred(&self) -> bool {
        self.kind & MODE_TYPE_PREFERRED != 0
    }

    pub fn is_interlaced(&self) -> bool {
        self.flags & MODE_FLAG_INTERLACE != 0
    }

    pub fn is_doublescan(&self) -> bool {
        self.flags & MODE_FLAG_DBLSCAN != 0
    }

    pub fn size(&self) -> (u32, u32) {
        (u32::from(self.hdisplay), u32::from(self.vdisplay))
    }

    /// Pixels per frame period and the pixel rate, as the kernel's `drm_mode_vrefresh` counts
    /// them (interlace doubles the field rate; double scan and vscan divide it).
    fn timing(&self) -> Option<(u128, u128)> {
        let mut num = u128::from(self.clock) * 1000;
        let mut den = u128::from(self.htotal) * u128::from(self.vtotal);
        if num == 0 || den == 0 {
            return None;
        }
        if self.is_interlaced() {
            num *= 2;
        }
        if self.is_doublescan() {
            den *= 2;
        }
        if self.vscan > 1 {
            den *= u128::from(self.vscan);
        }
        Some((num, den))
    }

    /// The exact refresh rate in mHz, from the timings (not the rounded `vrefresh`).
    pub fn refresh_mhz(&self) -> u32 {
        match self.timing() {
            Some((num, den)) => ((num * 1000 + den / 2) / den) as u32,
            None => self.vrefresh * 1000,
        }
    }

    /// The exact frame period in ns, from the timings. A clock on the rounded rate drifts by
    /// half a frame in a few seconds of idle.
    pub fn period_ns(&self) -> u64 {
        match self.timing() {
            Some((num, den)) => ((den * 1_000_000_000 + num / 2) / num) as u64,
            None => 1_000_000_000 / u64::from(self.vrefresh.max(1)),
        }
    }

    /// The `MODE_ID` blob payload (native endian, as the kernel reads it).
    pub fn to_blob(&self) -> [u8; Self::BLOB_LEN] {
        let mut b = [0u8; Self::BLOB_LEN];
        b[0..4].copy_from_slice(&self.clock.to_ne_bytes());
        let shorts = [
            self.hdisplay,
            self.hsync_start,
            self.hsync_end,
            self.htotal,
            self.hskew,
            self.vdisplay,
            self.vsync_start,
            self.vsync_end,
            self.vtotal,
            self.vscan,
        ];
        for (i, s) in shorts.iter().enumerate() {
            b[4 + 2 * i..6 + 2 * i].copy_from_slice(&s.to_ne_bytes());
        }
        b[24..28].copy_from_slice(&self.vrefresh.to_ne_bytes());
        b[28..32].copy_from_slice(&self.flags.to_ne_bytes());
        b[32..36].copy_from_slice(&self.kind.to_ne_bytes());
        let name = self.name.as_bytes();
        let n = name.len().min(31);
        b[36..36 + n].copy_from_slice(&name[..n]);
        b
    }

    /// Reads a `MODE_ID` blob payload back.
    pub fn from_blob(b: &[u8]) -> Option<Mode> {
        if b.len() < Self::BLOB_LEN {
            return None;
        }
        let u32_at = |at: usize| u32::from_ne_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        let u16_at = |at: usize| u16::from_ne_bytes([b[at], b[at + 1]]);
        let name_end = b[36..68]
            .iter()
            .position(|&c| c == 0)
            .map_or(68, |p| 36 + p);
        Some(Mode {
            name: String::from_utf8_lossy(&b[36..name_end]).into_owned(),
            clock: u32_at(0),
            hdisplay: u16_at(4),
            hsync_start: u16_at(6),
            hsync_end: u16_at(8),
            htotal: u16_at(10),
            hskew: u16_at(12),
            vdisplay: u16_at(14),
            vsync_start: u16_at(16),
            vsync_end: u16_at(18),
            vtotal: u16_at(20),
            vscan: u16_at(22),
            vrefresh: u32_at(24),
            flags: u32_at(28),
            kind: u32_at(32),
        })
    }

    /// "1920x1080@60.000".
    pub fn label(&self) -> String {
        let r = self.refresh_mhz();
        format!(
            "{}x{}@{}.{:03}{}",
            self.hdisplay,
            self.vdisplay,
            r / 1000,
            r % 1000,
            if self.is_interlaced() { "i" } else { "" }
        )
    }
}

/// Whether a connector has something attached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Connection {
    Connected,
    Disconnected,
    Unknown,
}

impl Connection {
    pub fn from_raw(v: u32) -> Connection {
        match v {
            1 => Connection::Connected,
            2 => Connection::Disconnected,
            _ => Connection::Unknown,
        }
    }
}

/// The kernel's name of a connector type (`drm_connector_enum_list`).
pub fn connector_kind_name(kind: u32) -> &'static str {
    match kind {
        1 => "VGA",
        2 => "DVI-I",
        3 => "DVI-D",
        4 => "DVI-A",
        5 => "Composite",
        6 => "SVIDEO",
        7 => "LVDS",
        8 => "Component",
        9 => "DIN",
        10 => "DP",
        11 => "HDMI-A",
        12 => "HDMI-B",
        13 => "TV",
        14 => "eDP",
        15 => "Virtual",
        16 => "DSI",
        17 => "DPI",
        18 => "Writeback",
        19 => "SPI",
        20 => "USB",
        _ => "Unknown",
    }
}

/// Whether a connector type is a built-in panel (it is enabled first and keeps the first slot).
pub fn is_internal_kind(kind: u32) -> bool {
    matches!(kind, 7 | 14 | 16 | 17)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connector {
    pub id: u32,
    /// `DRM_MODE_CONNECTOR_*`.
    pub kind: u32,
    pub kind_id: u32,
    /// "eDP-1", "HDMI-A-1": the name configuration refers to.
    pub name: String,
    pub connection: Connection,
    /// Physical size in mm.
    pub mm: [u32; 2],
    pub modes: Vec<Mode>,
    pub encoders: Vec<u32>,
    /// The encoder currently driving it (0: none).
    pub encoder: u32,
    pub props: Props,
}

impl Connector {
    pub fn name_of(kind: u32, kind_id: u32) -> String {
        format!("{}-{}", connector_kind_name(kind), kind_id)
    }

    pub fn is_connected(&self) -> bool {
        self.connection == Connection::Connected
    }

    /// The connector reports adaptive sync (`vrr_capable`).
    pub fn vrr_capable(&self) -> bool {
        self.props.value("vrr_capable") == Some(1)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Encoder {
    pub id: u32,
    pub kind: u32,
    /// The CRTC it is bound to (0: none).
    pub crtc: u32,
    /// Bit `i`: the CRTC at index `i` of the resources can drive it.
    pub possible_crtcs: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Crtc {
    pub id: u32,
    /// Position in the resources' CRTC list: the bit in `possible_crtcs`, and the pipe of a
    /// vblank query.
    pub index: usize,
    /// The mode it scans out, if any.
    pub mode: Option<Mode>,
    pub props: Props,
}

impl Crtc {
    pub fn is_active(&self) -> bool {
        self.props.value("ACTIVE") == Some(1)
    }
}

/// `type` of a plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaneKind {
    Overlay,
    Primary,
    Cursor,
}

impl PlaneKind {
    pub fn from_raw(v: u64) -> PlaneKind {
        match v {
            1 => PlaneKind::Primary,
            2 => PlaneKind::Cursor,
            _ => PlaneKind::Overlay,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plane {
    pub id: u32,
    pub kind: PlaneKind,
    pub possible_crtcs: u32,
    /// The CRTC it is attached to (0: none) and the framebuffer it shows (0: none).
    pub crtc: u32,
    pub fb: u32,
    /// The legacy format list (no modifiers).
    pub formats: Vec<u32>,
    /// `IN_FORMATS`, when the plane has it.
    pub in_formats: Vec<FormatModifiers>,
    pub props: Props,
}

impl Plane {
    /// The modifiers this plane accepts for `fourcc`. A plane without `IN_FORMATS` accepts the
    /// format with the implicit layout only (`MOD_INVALID`), if it lists it.
    pub fn modifiers_for(&self, fourcc: u32) -> Vec<u64> {
        if self.in_formats.is_empty() {
            return if self.formats.contains(&fourcc) {
                vec![super::formats::MOD_INVALID]
            } else {
                Vec::new()
            };
        }
        self.in_formats
            .iter()
            .find(|f| f.fourcc == fourcc)
            .map(|f| f.modifiers.clone())
            .unwrap_or_default()
    }

    pub fn can_drive(&self, crtc_index: usize) -> bool {
        crtc_index < 32 && self.possible_crtcs & (1 << crtc_index) != 0
    }
}

/// Device capabilities the host depends on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caps {
    pub cursor_width: u64,
    pub cursor_height: u64,
    pub addfb2_modifiers: bool,
    pub timestamp_monotonic: bool,
    pub async_page_flip: bool,
    pub atomic_async_page_flip: bool,
    pub crtc_in_vblank_event: bool,
    /// `DRM_PRIME_CAP_IMPORT | DRM_PRIME_CAP_EXPORT` bits.
    pub prime: u64,
}

/// Everything the host reads from one KMS device.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KmsSnapshot {
    pub driver: String,
    pub caps: Caps,
    pub crtcs: Vec<Crtc>,
    pub connectors: Vec<Connector>,
    pub encoders: Vec<Encoder>,
    pub planes: Vec<Plane>,
}

impl KmsSnapshot {
    pub fn connector(&self, id: u32) -> Option<&Connector> {
        self.connectors.iter().find(|c| c.id == id)
    }

    pub fn connector_named(&self, name: &str) -> Option<&Connector> {
        self.connectors.iter().find(|c| c.name == name)
    }

    pub fn crtc(&self, id: u32) -> Option<&Crtc> {
        self.crtcs.iter().find(|c| c.id == id)
    }

    pub fn encoder(&self, id: u32) -> Option<&Encoder> {
        self.encoders.iter().find(|e| e.id == id)
    }

    pub fn plane(&self, id: u32) -> Option<&Plane> {
        self.planes.iter().find(|p| p.id == id)
    }

    /// The CRTC currently driving a connector, through its encoder.
    pub fn current_crtc_of(&self, connector: &Connector) -> Option<u32> {
        let enc = self.encoder(connector.encoder)?;
        (enc.crtc != 0).then_some(enc.crtc)
    }

    /// Bit mask of the CRTC indices any of the connector's encoders can use.
    pub fn possible_crtcs_of(&self, connector: &Connector) -> u32 {
        connector
            .encoders
            .iter()
            .filter_map(|&e| self.encoder(e))
            .fold(0, |m, e| m | e.possible_crtcs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn mode_1080p60() -> Mode {
        Mode {
            name: "1920x1080".into(),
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
            flags: 0x5,
            kind: MODE_TYPE_PREFERRED | 0x40,
        }
    }

    #[test]
    fn the_period_comes_from_the_timings_not_the_rounded_rate() {
        let m = mode_1080p60();
        assert_eq!(m.period_ns(), 16_666_667);
        assert_eq!(m.refresh_mhz(), 60_000);
        let ntsc = Mode {
            clock: 148_352,
            ..m.clone()
        };
        assert_eq!(ntsc.refresh_mhz(), 59_940);
        assert_eq!(ntsc.period_ns(), 16_683_294);
        let i = Mode {
            flags: MODE_FLAG_INTERLACE,
            ..m
        };
        assert_eq!(i.refresh_mhz(), 120_000);
    }

    #[test]
    fn a_mode_blob_round_trips_in_the_kernels_layout() {
        let m = mode_1080p60();
        let b = m.to_blob();
        assert_eq!(b.len(), 68);
        assert_eq!(u32::from_ne_bytes([b[0], b[1], b[2], b[3]]), 148_500);
        assert_eq!(u16::from_ne_bytes([b[4], b[5]]), 1920);
        assert_eq!(u16::from_ne_bytes([b[20], b[21]]), 1125);
        assert_eq!(&b[36..45], b"1920x1080");
        assert_eq!(Mode::from_blob(&b), Some(m));
    }

    #[test]
    fn enum_and_bitmask_values_are_found_by_name() {
        let props = Props(vec![
            Prop {
                id: 7,
                name: "type".into(),
                value: 1,
                kind: PropKind::Enum(vec![
                    ("Overlay".into(), 0),
                    ("Primary".into(), 1),
                    ("Cursor".into(), 2),
                ]),
                immutable: true,
                atomic: false,
            },
            Prop {
                id: 9,
                name: "rotation".into(),
                value: 1,
                kind: PropKind::Bitmask(vec![
                    ("rotate-0".into(), 0),
                    ("rotate-180".into(), 2),
                    ("reflect-x".into(), 4),
                ]),
                immutable: false,
                atomic: false,
            },
        ]);
        assert_eq!(props.enum_value("type", "Cursor"), Some(2));
        assert_eq!(props.enum_value("rotation", "rotate-0"), Some(1));
        assert_eq!(props.enum_value("rotation", "rotate-180"), Some(4));
        assert_eq!(props.id("rotation"), Some(9));
        assert_eq!(props.enum_value("rotation", "rotate-90"), None);
    }

    #[test]
    fn connector_names_follow_the_kernel() {
        assert_eq!(Connector::name_of(14, 1), "eDP-1");
        assert_eq!(Connector::name_of(11, 1), "HDMI-A-1");
        assert_eq!(Connector::name_of(10, 3), "DP-3");
        assert!(is_internal_kind(14) && !is_internal_kind(11));
    }
}
