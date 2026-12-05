//! The on-disk encoding of scene ops and records.
//!
//! Hand-written and explicit, so the format is the journal's and not a library's: integers are
//! LEB128 (signed ones zigzag), floats are their IEEE bits, ids are 16 bytes, texts and lists
//! carry their length. Every enum has a one-byte tag; tags are never reused or renumbered. A tag
//! this version does not know is reported as [`DecodeError::Tag`], and the reader skips that one
//! entry with a notice (`02f` §15.6). A change of layout takes a new tag.

use std::fmt;
use std::sync::Arc;

use lince_scene::model::*;
use lince_scene::op::*;
use lince_scene::pid::Pid;

/// Why bytes could not be decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The bytes ended inside a value.
    Truncated,
    /// A tag this version does not know.
    Tag { what: &'static str, tag: u8 },
    /// A length larger than the bytes that remain.
    Length,
    /// A text that is not UTF-8.
    Utf8,
    /// A LEB128 integer longer than ten bytes.
    Varint,
    /// Bytes left over after a complete value.
    Trailing,
    /// Setting values nested deeper than [`MAX_VALUE_DEPTH`] lists.
    Depth,
}

/// The deepest nesting of lists in a setting value that decodes: a file from elsewhere (a custom
/// Castle) cannot exhaust the reader's stack.
pub const MAX_VALUE_DEPTH: usize = 32;

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::Truncated => f.write_str("truncated"),
            DecodeError::Tag { what, tag } => write!(f, "unknown {what} tag {tag}"),
            DecodeError::Length => f.write_str("length past the end"),
            DecodeError::Utf8 => f.write_str("text is not UTF-8"),
            DecodeError::Varint => f.write_str("integer too long"),
            DecodeError::Trailing => f.write_str("bytes after the value"),
            DecodeError::Depth => f.write_str("values nested too deep"),
        }
    }
}

impl std::error::Error for DecodeError {}

pub type Decoded<T> = Result<T, DecodeError>;

/// Appends encoded values to a byte vector.
pub struct Writer<'a> {
    pub buf: &'a mut Vec<u8>,
}

impl Writer<'_> {
    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn var(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.buf.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
    }

    pub fn ivar(&mut self, v: i64) {
        self.var(((v << 1) ^ (v >> 63)) as u64);
    }

    pub fn f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_bits().to_le_bytes());
    }

    pub fn f64(&mut self, v: f64) {
        self.buf.extend_from_slice(&v.to_bits().to_le_bytes());
    }

    pub fn pid(&mut self, v: Pid) {
        self.buf.extend_from_slice(&v.0.to_le_bytes());
    }

    pub fn bytes(&mut self, v: &[u8]) {
        self.var(v.len() as u64);
        self.buf.extend_from_slice(v);
    }

    pub fn text(&mut self, v: &str) {
        self.bytes(v.as_bytes());
    }

    pub fn put<T: Codec>(&mut self, v: &T) {
        v.put(self);
    }
}

/// Reads encoded values from a byte slice.
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Reader<'a> {
        Reader { buf, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }

    /// Fails unless every byte was consumed.
    pub fn finish(&self) -> Decoded<()> {
        if self.remaining() == 0 {
            Ok(())
        } else {
            Err(DecodeError::Trailing)
        }
    }

    fn take(&mut self, n: usize) -> Decoded<&'a [u8]> {
        if self.remaining() < n {
            return Err(DecodeError::Truncated);
        }
        let out = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    /// The next `N` bytes as they are.
    pub fn array<const N: usize>(&mut self) -> Decoded<[u8; N]> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub fn u8(&mut self) -> Decoded<u8> {
        Ok(self.take(1)?[0])
    }

    pub fn bool(&mut self) -> Decoded<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            tag => Err(DecodeError::Tag { what: "bool", tag }),
        }
    }

    pub fn u32(&mut self) -> Decoded<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn var(&mut self) -> Decoded<u64> {
        let mut out = 0u64;
        for i in 0..10 {
            let b = self.u8()?;
            out |= u64::from(b & 0x7F) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        Err(DecodeError::Varint)
    }

    pub fn ivar(&mut self) -> Decoded<i64> {
        let v = self.var()?;
        Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
    }

    pub fn f32(&mut self) -> Decoded<f32> {
        Ok(f32::from_bits(u32::from_le_bytes(self.array()?)))
    }

    pub fn f64(&mut self) -> Decoded<f64> {
        Ok(f64::from_bits(u64::from_le_bytes(self.array()?)))
    }

    pub fn pid(&mut self) -> Decoded<Pid> {
        Ok(Pid(u128::from_le_bytes(self.array()?)))
    }

    /// A count of items each at least `min_item` bytes long, checked against what remains so
    /// that a damaged count cannot ask for a huge allocation.
    pub fn count(&mut self, min_item: usize) -> Decoded<usize> {
        let n = usize::try_from(self.var()?).map_err(|_| DecodeError::Length)?;
        if n.saturating_mul(min_item.max(1)) > self.remaining() {
            return Err(DecodeError::Length);
        }
        Ok(n)
    }

    pub fn bytes(&mut self) -> Decoded<&'a [u8]> {
        let n = self.count(1)?;
        self.take(n)
    }

    pub fn text(&mut self) -> Decoded<Text> {
        let raw = self.bytes()?;
        std::str::from_utf8(raw)
            .map(Text::from)
            .map_err(|_| DecodeError::Utf8)
    }

    pub fn get<T: Codec>(&mut self) -> Decoded<T> {
        T::get(self)
    }
}

/// A value with an encoding.
pub trait Codec: Sized {
    fn put(&self, w: &mut Writer<'_>);
    fn get(r: &mut Reader<'_>) -> Decoded<Self>;
}

/// The encoded size of a value.
pub fn encoded_len<T: Codec>(v: &T) -> usize {
    let mut buf = Vec::new();
    v.put(&mut Writer { buf: &mut buf });
    buf.len()
}

/// Encodes a value into a fresh vector.
pub fn encode<T: Codec>(v: &T) -> Vec<u8> {
    let mut buf = Vec::new();
    v.put(&mut Writer { buf: &mut buf });
    buf
}

/// Decodes a value that fills `bytes` exactly.
pub fn decode<T: Codec>(bytes: &[u8]) -> Decoded<T> {
    let mut r = Reader::new(bytes);
    let v = T::get(&mut r)?;
    r.finish()?;
    Ok(v)
}

fn bad(what: &'static str, tag: u8) -> DecodeError {
    DecodeError::Tag { what, tag }
}

impl Codec for Pid {
    fn put(&self, w: &mut Writer<'_>) {
        w.pid(*self);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        r.pid()
    }
}

impl Codec for Text {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(self);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        r.text()
    }
}

impl Codec for f32 {
    fn put(&self, w: &mut Writer<'_>) {
        w.f32(*self);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        r.f32()
    }
}

impl<T: Codec> Codec for Option<T> {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            None => w.u8(0),
            Some(v) => {
                w.u8(1);
                v.put(w);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        match r.u8()? {
            0 => Ok(None),
            1 => Ok(Some(T::get(r)?)),
            tag => Err(bad("option", tag)),
        }
    }
}

impl<T: Codec> Codec for Vec<T> {
    fn put(&self, w: &mut Writer<'_>) {
        w.var(self.len() as u64);
        for v in self {
            v.put(w);
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let n = r.count(1)?;
        (0..n).map(|_| T::get(r)).collect()
    }
}

impl<T: Codec> Codec for Box<T> {
    fn put(&self, w: &mut Writer<'_>) {
        (**self).put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Box::new(T::get(r)?))
    }
}

impl<A: Codec, B: Codec> Codec for (A, B) {
    fn put(&self, w: &mut Writer<'_>) {
        self.0.put(w);
        self.1.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok((A::get(r)?, B::get(r)?))
    }
}

impl<const N: usize> Codec for [f32; N] {
    fn put(&self, w: &mut Writer<'_>) {
        for v in self {
            w.f32(*v);
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = r.f32()?;
        }
        Ok(out)
    }
}

impl Codec for WorldPos {
    fn put(&self, w: &mut Writer<'_>) {
        for c in self.cell {
            w.ivar(c);
        }
        for o in self.offset {
            w.f64(o);
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(WorldPos {
            cell: [r.ivar()?, r.ivar()?, r.ivar()?],
            offset: [r.f64()?, r.f64()?, r.f64()?],
        })
    }
}

impl Codec for Pin {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.anchor);
        w.put(&self.offset);
        w.f32(self.scale);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Pin {
            anchor: r.get()?,
            offset: r.get()?,
            scale: r.f32()?,
        })
    }
}

/// A pin as the first layout wrote it (no offset): read only, from older entries and snapshots.
struct PinV1(Pin);

impl Codec for PinV1 {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.0.anchor);
        w.f32(self.0.scale);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(PinV1(Pin {
            anchor: r.get()?,
            offset: [0.0, 0.0],
            scale: r.f32()?,
        }))
    }
}

impl Codec for Visibility {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Visibility::Always => w.u8(1),
            Visibility::EditMode => w.u8(2),
            Visibility::OnDemand => w.u8(3),
            Visibility::Reveal { trigger, hide_ms } => {
                w.u8(4);
                w.pid(*trigger);
                w.var(u64::from(*hide_ms));
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => Visibility::Always,
            2 => Visibility::EditMode,
            3 => Visibility::OnDemand,
            4 => Visibility::Reveal {
                trigger: r.pid()?,
                hide_ms: u32::try_from(r.var()?).map_err(|_| DecodeError::Length)?,
            },
            tag => return Err(bad("visibility", tag)),
        })
    }
}

impl Codec for Content {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Content::Empty => w.u8(0),
            Content::Native { kind } => {
                w.u8(1);
                w.text(kind);
            }
            Content::Record { record, owner } => {
                w.u8(2);
                w.text(record);
                w.put(owner);
            }
            Content::Area => w.u8(3),
            Content::Program { app_id, command } => {
                w.u8(4);
                w.text(app_id);
                w.put(command);
            }
            Content::Portal { workspace } => {
                w.u8(5);
                w.pid(*workspace);
            }
            Content::Model { source } => {
                w.u8(6);
                w.text(source);
            }
            Content::Splat { source } => {
                w.u8(7);
                w.text(source);
            }
            Content::Light => w.u8(8),
            Content::Member { owner, key, record } => {
                w.u8(9);
                w.pid(*owner);
                w.var(*key);
                w.text(record);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            0 => Content::Empty,
            1 => Content::Native { kind: r.text()? },
            2 => Content::Record {
                record: r.text()?,
                owner: r.get()?,
            },
            3 => Content::Area,
            4 => Content::Program {
                app_id: r.text()?,
                command: r.get()?,
            },
            5 => Content::Portal {
                workspace: r.pid()?,
            },
            6 => Content::Model { source: r.text()? },
            7 => Content::Splat { source: r.text()? },
            8 => Content::Light,
            9 => Content::Member {
                owner: r.pid()?,
                key: r.var()?,
                record: r.text()?,
            },
            tag => return Err(bad("content", tag)),
        })
    }
}

impl Codec for Summary {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.title);
        w.u32(self.colour);
        w.u32(self.accent);
        w.var(u64::from(self.icon));
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Summary {
            title: r.text()?,
            colour: r.u32()?,
            accent: r.u32()?,
            icon: u16::try_from(r.var()?).map_err(|_| DecodeError::Length)?,
        })
    }
}

impl Codec for RoomMember {
    fn put(&self, w: &mut Writer<'_>) {
        w.pid(self.room);
        w.u8(match self.role {
            RoomRole::Content => 0,
            RoomRole::Floor => 1,
            RoomRole::Wall => 2,
            RoomRole::Desk => 3,
            RoomRole::Computer => 4,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let room = r.pid()?;
        let role = match r.u8()? {
            0 => RoomRole::Content,
            1 => RoomRole::Floor,
            2 => RoomRole::Wall,
            3 => RoomRole::Desk,
            4 => RoomRole::Computer,
            tag => return Err(bad("room role", tag)),
        };
        Ok(RoomMember { room, role })
    }
}

/// A placement in the current layout (version 2: the pin's offset, visibility and layer). The
/// layout has its own tags where a placement is written whole (`SceneOp::AddPlacement`, the
/// snapshot's placement record); version 1 is read with [`placement_v1`].
impl Codec for Placement {
    fn put(&self, w: &mut Writer<'_>) {
        w.pid(self.pid);
        w.pid(self.workspace);
        w.put(&self.content);
        w.put(&self.pos);
        w.put(&self.natural);
        w.f32(self.depth);
        w.put(&self.orientation);
        w.put(&self.pin);
        w.var(u64::from(self.flags.0));
        w.put(&self.group);
        w.put(&self.room);
        w.put(&self.summary);
        w.put(&self.visibility);
        w.u8(self.layer);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Placement {
            pid: r.pid()?,
            workspace: r.pid()?,
            content: r.get()?,
            pos: r.get()?,
            natural: r.get()?,
            depth: r.f32()?,
            orientation: r.get()?,
            pin: r.get()?,
            flags: PlacementFlags(u32::try_from(r.var()?).map_err(|_| DecodeError::Length)?),
            group: r.get()?,
            room: r.get()?,
            summary: r.get()?,
            visibility: r.get()?,
            layer: r.u8()?,
        })
    }
}

/// A placement in the first layout: a pin without offset, no visibility or layer (shown always,
/// layer 0).
pub(crate) fn placement_v1(r: &mut Reader<'_>) -> Decoded<Placement> {
    Ok(Placement {
        pid: r.pid()?,
        workspace: r.pid()?,
        content: r.get()?,
        pos: r.get()?,
        natural: r.get()?,
        depth: r.f32()?,
        orientation: r.get()?,
        pin: r.get::<Option<PinV1>>()?.map(|p| p.0),
        flags: PlacementFlags(u32::try_from(r.var()?).map_err(|_| DecodeError::Length)?),
        group: r.get()?,
        room: r.get()?,
        summary: r.get()?,
        visibility: Visibility::Always,
        layer: 0,
    })
}

impl Codec for FlatCamera {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.centre);
        w.f64(self.zoom);
        w.f32(self.rot);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(FlatCamera {
            centre: r.get()?,
            zoom: r.f64()?,
            rot: r.f32()?,
        })
    }
}

impl Codec for Cameras {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self.dim {
            Dim::Flat => 0,
            Dim::Spatial => 1,
        });
        w.put(&self.flat);
        w.put(&self.spatial.pos);
        w.put(&self.spatial.orient);
        w.f32(self.spatial.fov_y);
        w.f32(self.spatial.near);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let dim = match r.u8()? {
            0 => Dim::Flat,
            1 => Dim::Spatial,
            tag => return Err(bad("camera dimension", tag)),
        };
        Ok(Cameras {
            dim,
            flat: r.get()?,
            spatial: SpatialCamera {
                pos: r.get()?,
                orient: r.get()?,
                fov_y: r.f32()?,
                near: r.f32()?,
            },
        })
    }
}

impl Codec for View3d {
    fn put(&self, w: &mut Writer<'_>) {
        w.f64(self.working_plane);
        w.f64(self.selection_depth);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(View3d {
            working_plane: r.f64()?,
            selection_depth: r.f64()?,
        })
    }
}

impl Codec for WidthSpec {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            WidthSpec::Third => w.u8(0),
            WidthSpec::Half => w.u8(1),
            WidthSpec::TwoThirds => w.u8(2),
            WidthSpec::Full => w.u8(3),
            WidthSpec::Fraction(f) => {
                w.u8(4);
                w.f32(*f);
            }
            WidthSpec::Px(px) => {
                w.u8(5);
                w.f32(*px);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            0 => WidthSpec::Third,
            1 => WidthSpec::Half,
            2 => WidthSpec::TwoThirds,
            3 => WidthSpec::Full,
            4 => WidthSpec::Fraction(r.f32()?),
            5 => WidthSpec::Px(r.f32()?),
            tag => return Err(bad("width", tag)),
        })
    }
}

impl Codec for Tile {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.members);
        w.var(u64::from(self.active));
        match self.height {
            HeightSpec::Auto(weight) => {
                w.u8(0);
                w.f32(weight);
            }
            HeightSpec::Px(px) => {
                w.u8(1);
                w.f32(px);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let members = r.get()?;
        let active = u16::try_from(r.var()?).map_err(|_| DecodeError::Length)?;
        let height = match r.u8()? {
            0 => HeightSpec::Auto(r.f32()?),
            1 => HeightSpec::Px(r.f32()?),
            tag => return Err(bad("height", tag)),
        };
        Ok(Tile {
            members,
            active,
            height,
        })
    }
}

impl Codec for TileColumn {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.width);
        w.put(&self.tiles);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(TileColumn {
            width: r.get()?,
            tiles: r.get()?,
        })
    }
}

impl Codec for Arrangement {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self.mode {
            TileMode::Off => 0,
            TileMode::Columns => 1,
            TileMode::Row => 2,
            TileMode::Column => 3,
            TileMode::Grid => 4,
        });
        w.f32(self.gap);
        w.put(&self.columns);
        w.f64(self.strip_x);
        w.f32(self.zoom);
        w.put(&self.focus);
        w.put(&self.saved_camera);
        w.put(&self.width_presets);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let mode = match r.u8()? {
            0 => TileMode::Off,
            1 => TileMode::Columns,
            2 => TileMode::Row,
            3 => TileMode::Column,
            4 => TileMode::Grid,
            tag => return Err(bad("tile mode", tag)),
        };
        Ok(Arrangement {
            mode,
            gap: r.f32()?,
            columns: r.get()?,
            strip_x: r.f64()?,
            zoom: r.f32()?,
            focus: r.get()?,
            saved_camera: r.get()?,
            width_presets: r.get()?,
        })
    }
}

impl Codec for Workspace {
    fn put(&self, w: &mut Writer<'_>) {
        w.pid(self.pid);
        w.text(&self.name);
        w.ivar(i64::from(self.order));
        w.put(&self.z_order);
        w.put(&self.cameras);
        w.put(&self.arrangement);
        w.put(&self.view3d);
        w.bool(self.physics);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Workspace {
            pid: r.pid()?,
            name: r.text()?,
            order: i32::try_from(r.ivar()?).map_err(|_| DecodeError::Length)?,
            z_order: r.get()?,
            cameras: r.get()?,
            arrangement: r.get()?,
            view3d: r.get()?,
            physics: r.bool()?,
        })
    }
}

fn put_points(w: &mut Writer<'_>, points: &[[f32; 2]]) {
    w.var(points.len() as u64);
    for p in points {
        w.put(p);
    }
}

fn get_points(r: &mut Reader<'_>) -> Decoded<Arc<[[f32; 2]]>> {
    let n = r.count(8)?;
    (0..n).map(|_| r.get::<[f32; 2]>()).collect()
}

impl Codec for Area {
    fn put(&self, w: &mut Writer<'_>) {
        w.pid(self.pid);
        match &self.shape {
            Shape::Box => w.u8(0),
            Shape::Ellipse => w.u8(1),
            Shape::Polygon(points) => {
                w.u8(2);
                put_points(w, points);
            }
            Shape::Freehand(points) => {
                w.u8(3);
                put_points(w, points);
            }
        }
        match self.reach {
            Reach::Unlimited => w.u8(0),
            Reach::Square { radius } => {
                w.u8(1);
                w.f32(radius);
            }
            Reach::Shape { radius } => {
                w.u8(2);
                w.f32(radius);
            }
        }
        w.put(&self.depth);
        w.bool(self.right_edge_outside);
        w.bool(self.enabled);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let pid = r.pid()?;
        let shape = match r.u8()? {
            0 => Shape::Box,
            1 => Shape::Ellipse,
            2 => Shape::Polygon(get_points(r)?),
            3 => Shape::Freehand(get_points(r)?),
            tag => return Err(bad("shape", tag)),
        };
        let reach = match r.u8()? {
            0 => Reach::Unlimited,
            1 => Reach::Square { radius: r.f32()? },
            2 => Reach::Shape { radius: r.f32()? },
            tag => return Err(bad("reach", tag)),
        };
        Ok(Area {
            pid,
            shape,
            reach,
            depth: r.get()?,
            right_edge_outside: r.bool()?,
            enabled: r.bool()?,
        })
    }
}

impl Codec for Group {
    fn put(&self, w: &mut Writer<'_>) {
        w.pid(self.pid);
        w.put(&self.parent);
        w.put(&self.name);
        w.put(&self.orientation);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Group {
            pid: r.pid()?,
            parent: r.get()?,
            name: r.get()?,
            orientation: r.get()?,
        })
    }
}

impl Codec for Room {
    fn put(&self, w: &mut Writer<'_>) {
        w.pid(self.pid);
        w.pid(self.workspace);
        w.text(&self.name);
        w.put(&self.home);
        w.put(&self.home_orient);
        w.put(&self.ambient);
        w.put(&self.parent);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Room {
            pid: r.pid()?,
            workspace: r.pid()?,
            name: r.text()?,
            home: r.get()?,
            home_orient: r.get()?,
            ambient: r.get()?,
            parent: r.get()?,
        })
    }
}

impl Codec for Output {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.workspace);
        w.put(&self.history);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Output {
            workspace: r.get()?,
            history: r.get()?,
        })
    }
}

impl Codec for Value {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Value::Bool(v) => {
                w.u8(1);
                w.bool(*v);
            }
            Value::Int(v) => {
                w.u8(2);
                w.ivar(*v);
            }
            Value::Float(v) => {
                w.u8(3);
                w.f64(*v);
            }
            Value::Text(v) => {
                w.u8(4);
                w.text(v);
            }
            Value::Bytes(v) => {
                w.u8(5);
                w.bytes(v);
            }
            Value::Pid(v) => {
                w.u8(6);
                w.pid(*v);
            }
            Value::List(items) => {
                w.u8(7);
                w.var(items.len() as u64);
                for item in items.iter() {
                    item.put(w);
                }
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        value_at(r, 0)
    }
}

/// A value inside `depth` lists.
fn value_at(r: &mut Reader<'_>, depth: usize) -> Decoded<Value> {
    Ok(match r.u8()? {
        1 => Value::Bool(r.bool()?),
        2 => Value::Int(r.ivar()?),
        3 => Value::Float(r.f64()?),
        4 => Value::Text(r.text()?),
        5 => Value::Bytes(Arc::from(r.bytes()?)),
        6 => Value::Pid(r.pid()?),
        7 => {
            if depth >= MAX_VALUE_DEPTH {
                return Err(DecodeError::Depth);
            }
            let n = r.count(2)?;
            Value::List(
                (0..n)
                    .map(|_| value_at(r, depth + 1))
                    .collect::<Decoded<Arc<[Value]>>>()?,
            )
        }
        tag => return Err(bad("value", tag)),
    })
}

impl Codec for ZAt {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            ZAt::Top => w.u8(0),
            ZAt::Bottom => w.u8(1),
            ZAt::Above(pid) => {
                w.u8(2);
                w.pid(*pid);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            0 => ZAt::Top,
            1 => ZAt::Bottom,
            2 => ZAt::Above(r.pid()?),
            tag => return Err(bad("stack position", tag)),
        })
    }
}

impl Codec for PlacementValue {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            PlacementValue::Pos(v) => {
                w.u8(1);
                w.put(v);
            }
            PlacementValue::Natural(v) => {
                w.u8(2);
                w.put(v);
            }
            PlacementValue::Depth(v) => {
                w.u8(3);
                w.f32(*v);
            }
            PlacementValue::Orientation(v) => {
                w.u8(4);
                w.put(v);
            }
            PlacementValue::Pin(v) => {
                w.u8(11);
                w.put(v);
            }
            PlacementValue::Flags(v) => {
                w.u8(6);
                w.var(u64::from(v.0));
            }
            PlacementValue::Group(v) => {
                w.u8(7);
                w.put(v);
            }
            PlacementValue::Room(v) => {
                w.u8(8);
                w.put(v);
            }
            PlacementValue::Content(v) => {
                w.u8(9);
                w.put(v);
            }
            PlacementValue::Summary(v) => {
                w.u8(10);
                w.put(v);
            }
            PlacementValue::Visibility(v) => {
                w.u8(12);
                w.put(v);
            }
            PlacementValue::Layer(v) => {
                w.u8(13);
                w.u8(*v);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => PlacementValue::Pos(r.get()?),
            2 => PlacementValue::Natural(r.get()?),
            3 => PlacementValue::Depth(r.f32()?),
            4 => PlacementValue::Orientation(r.get()?),
            5 => PlacementValue::Pin(r.get::<Option<PinV1>>()?.map(|p| p.0)),
            6 => PlacementValue::Flags(PlacementFlags(
                u32::try_from(r.var()?).map_err(|_| DecodeError::Length)?,
            )),
            7 => PlacementValue::Group(r.get()?),
            8 => PlacementValue::Room(r.get()?),
            9 => PlacementValue::Content(r.get()?),
            10 => PlacementValue::Summary(r.get()?),
            11 => PlacementValue::Pin(r.get()?),
            12 => PlacementValue::Visibility(r.get()?),
            13 => PlacementValue::Layer(r.u8()?),
            tag => return Err(bad("placement field", tag)),
        })
    }
}

impl Codec for WorkspaceValue {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            WorkspaceValue::Name(v) => {
                w.u8(1);
                w.text(v);
            }
            WorkspaceValue::Order(v) => {
                w.u8(2);
                w.ivar(i64::from(*v));
            }
            WorkspaceValue::Cameras(v) => {
                w.u8(3);
                w.put(v);
            }
            WorkspaceValue::Arrangement(v) => {
                w.u8(4);
                w.put(v);
            }
            WorkspaceValue::View3d(v) => {
                w.u8(5);
                w.put(v);
            }
            WorkspaceValue::Physics(v) => {
                w.u8(6);
                w.bool(*v);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => WorkspaceValue::Name(r.text()?),
            2 => WorkspaceValue::Order(i32::try_from(r.ivar()?).map_err(|_| DecodeError::Length)?),
            3 => WorkspaceValue::Cameras(r.get()?),
            4 => WorkspaceValue::Arrangement(r.get()?),
            5 => WorkspaceValue::View3d(r.get()?),
            6 => WorkspaceValue::Physics(r.bool()?),
            tag => return Err(bad("workspace field", tag)),
        })
    }
}

impl Codec for SceneOp {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            SceneOp::AddWorkspace(nw) => {
                w.u8(1);
                w.put(&nw.workspace);
                w.put(&nw.settings);
            }
            SceneOp::RemoveWorkspace(pid) => {
                w.u8(2);
                w.pid(*pid);
            }
            SceneOp::SetWorkspace { pid, value } => {
                w.u8(3);
                w.pid(*pid);
                w.put(value);
            }
            SceneOp::AddPlacement(np) => {
                w.u8(17);
                w.put(&np.placement);
                w.put(&np.at);
                w.put(&np.area);
                w.put(&np.settings);
            }
            SceneOp::RemovePlacement(pid) => {
                w.u8(5);
                w.pid(*pid);
            }
            SceneOp::SetPlacement { pid, value } => {
                w.u8(6);
                w.pid(*pid);
                w.put(value);
            }
            SceneOp::Stack { pid, workspace, at } => {
                w.u8(7);
                w.pid(*pid);
                w.pid(*workspace);
                w.put(at);
            }
            SceneOp::SetArea(area) => {
                w.u8(8);
                w.put(area);
            }
            SceneOp::AddGroup { group, settings } => {
                w.u8(9);
                w.put(group);
                w.put(settings);
            }
            SceneOp::RemoveGroup(pid) => {
                w.u8(10);
                w.pid(*pid);
            }
            SceneOp::SetGroup(group) => {
                w.u8(11);
                w.put(group);
            }
            SceneOp::AddRoom { room, settings } => {
                w.u8(12);
                w.put(room);
                w.put(settings);
            }
            SceneOp::RemoveRoom(pid) => {
                w.u8(13);
                w.pid(*pid);
            }
            SceneOp::SetRoom(room) => {
                w.u8(14);
                w.put(room);
            }
            SceneOp::SetOutput { key, output } => {
                w.u8(15);
                w.text(key);
                w.put(output);
            }
            SceneOp::Setting { pid, key, value } => {
                w.u8(16);
                w.pid(*pid);
                w.text(key);
                w.put(value);
            }
            SceneOp::SetMaterial(m) => {
                w.u8(18);
                w.put(m);
            }
            SceneOp::RemoveMaterial(pid) => {
                w.u8(19);
                w.pid(*pid);
            }
            SceneOp::SetSpatial { pid, spatial } => {
                w.u8(20);
                w.pid(*pid);
                w.put(spatial);
            }
            SceneOp::SetLighting {
                workspace,
                lighting,
            } => {
                w.u8(21);
                w.pid(*workspace);
                w.put(lighting);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: r.get()?,
                settings: r.get()?,
            })),
            2 => SceneOp::RemoveWorkspace(r.pid()?),
            3 => SceneOp::SetWorkspace {
                pid: r.pid()?,
                value: r.get()?,
            },
            4 => SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: placement_v1(r)?,
                at: r.get()?,
                area: r.get()?,
                settings: r.get()?,
            })),
            17 => SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: r.get()?,
                at: r.get()?,
                area: r.get()?,
                settings: r.get()?,
            })),
            5 => SceneOp::RemovePlacement(r.pid()?),
            6 => SceneOp::SetPlacement {
                pid: r.pid()?,
                value: r.get()?,
            },
            7 => SceneOp::Stack {
                pid: r.pid()?,
                workspace: r.pid()?,
                at: r.get()?,
            },
            8 => SceneOp::SetArea(r.get()?),
            9 => SceneOp::AddGroup {
                group: r.get()?,
                settings: r.get()?,
            },
            10 => SceneOp::RemoveGroup(r.pid()?),
            11 => SceneOp::SetGroup(r.get()?),
            12 => SceneOp::AddRoom {
                room: r.get()?,
                settings: r.get()?,
            },
            13 => SceneOp::RemoveRoom(r.pid()?),
            14 => SceneOp::SetRoom(r.get()?),
            15 => SceneOp::SetOutput {
                key: r.text()?,
                output: r.get()?,
            },
            16 => SceneOp::Setting {
                pid: r.pid()?,
                key: r.text()?,
                value: r.get()?,
            },
            18 => SceneOp::SetMaterial(r.get()?),
            19 => SceneOp::RemoveMaterial(r.pid()?),
            20 => SceneOp::SetSpatial {
                pid: r.pid()?,
                spatial: r.get()?,
            },
            21 => SceneOp::SetLighting {
                workspace: r.pid()?,
                lighting: r.get()?,
            },
            tag => return Err(bad("op", tag)),
        })
    }
}

/// One journal entry: an op with its sequence number, wall-clock time and undo group.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub seq: u64,
    /// Unix milliseconds when the journal received it.
    pub time_ms: u64,
    pub group: UndoGroup,
    /// The last entry of its batch: entries since the previous end are recovered all or none.
    pub end: bool,
    pub op: SceneOp,
}

impl Entry {
    /// Decodes the header fields and, separately, the op, so that an op of an unknown kind still
    /// yields its sequence number and batch boundary.
    pub fn decode_parts(bytes: &[u8]) -> Decoded<(u64, u64, UndoGroup, bool, Decoded<SceneOp>)> {
        let mut r = Reader::new(bytes);
        let seq = r.var()?;
        let time_ms = r.var()?;
        let group = r.var()?;
        let end = r.u8()? & 1 == 1;
        let op = SceneOp::get(&mut r).and_then(|op| r.finish().map(|()| op));
        Ok((seq, time_ms, group, end, op))
    }
}

/// Encodes an entry from its parts without building an [`Entry`].
pub fn put_entry(
    w: &mut Writer<'_>,
    seq: u64,
    time_ms: u64,
    group: UndoGroup,
    end: bool,
    op: &SceneOp,
) {
    w.var(seq);
    w.var(time_ms);
    w.var(group);
    w.u8(u8::from(end));
    w.put(op);
}

impl Codec for Entry {
    fn put(&self, w: &mut Writer<'_>) {
        put_entry(w, self.seq, self.time_ms, self.group, self.end, &self.op);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Entry {
            seq: r.var()?,
            time_ms: r.var()?,
            group: r.var()?,
            end: r.u8()? & 1 == 1,
            op: r.get()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Rng, random_op, seed_scene};

    #[test]
    fn nested_values_stop_at_their_depth() {
        let nest =
            |levels: usize| (0..levels).fold(Value::Int(1), |v, _| Value::List(Arc::from(vec![v])));
        let encode = |v: &Value| {
            let mut buf = Vec::new();
            Writer { buf: &mut buf }.put(v);
            buf
        };
        let ok = nest(MAX_VALUE_DEPTH);
        assert_eq!(Reader::new(&encode(&ok)).get::<Value>(), Ok(ok));
        assert_eq!(
            Reader::new(&encode(&nest(MAX_VALUE_DEPTH + 1))).get::<Value>(),
            Err(DecodeError::Depth)
        );
        let mut deep = Vec::new();
        for _ in 0..1_000_000 {
            deep.extend_from_slice(&[7, 1]);
        }
        assert_eq!(Reader::new(&deep).get::<Value>(), Err(DecodeError::Depth));
    }

    #[test]
    fn integers_round_trip() {
        for v in [0u64, 1, 127, 128, 300, u64::from(u32::MAX), u64::MAX] {
            let mut buf = Vec::new();
            Writer { buf: &mut buf }.var(v);
            assert_eq!(Reader::new(&buf).var(), Ok(v));
        }
        for v in [0i64, -1, 1, i64::MIN, i64::MAX, -300] {
            let mut buf = Vec::new();
            Writer { buf: &mut buf }.ivar(v);
            assert_eq!(Reader::new(&buf).ivar(), Ok(v));
        }
        assert_eq!(Reader::new(&[0xFF; 11]).var(), Err(DecodeError::Varint));
    }

    #[test]
    fn ops_round_trip_and_truncation_is_detected() {
        let mut rng = Rng::new(7);
        let mut checked = 0;
        for _ in 0..200 {
            let scene = seed_scene(&mut rng, 2, 8);
            for _ in 0..30 {
                let op = random_op(&mut rng, &scene);
                let bytes = encode(&op);
                assert_eq!(decode::<SceneOp>(&bytes).as_ref(), Ok(&op));
                for cut in [0, bytes.len() / 2, bytes.len() - 1] {
                    assert!(decode::<SceneOp>(&bytes[..cut]).is_err());
                }
                checked += 1;
            }
        }
        assert_eq!(checked, 6_000);
    }

    #[test]
    fn scene_records_round_trip() {
        let mut rng = Rng::new(11);
        let scene = seed_scene(&mut rng, 4, 40);
        for ws in scene.workspaces.values() {
            assert_eq!(decode::<Workspace>(&encode(ws)).as_ref(), Ok(ws));
        }
        for p in scene.placements.values() {
            assert_eq!(decode::<Placement>(&encode(p)).as_ref(), Ok(p));
        }
        for a in scene.areas.values() {
            assert_eq!(decode::<Area>(&encode(a)).as_ref(), Ok(a));
        }
    }

    #[test]
    fn the_first_placement_layout_is_still_read() {
        let mut p = Placement::new(
            Pid(5),
            Pid(1),
            Content::Native {
                kind: "card".into(),
            },
            WorldPos::from_units([1.0, 2.0, 0.0]),
            [320.0, 96.0],
        );
        p.pin = Some(Pin {
            anchor: [0.0, 1.0],
            offset: [0.0, 0.0],
            scale: 1.5,
        });
        let v1 = |w: &mut Writer<'_>, p: &Placement| {
            w.pid(p.pid);
            w.pid(p.workspace);
            w.put(&p.content);
            w.put(&p.pos);
            w.put(&p.natural);
            w.f32(p.depth);
            w.put(&p.orientation);
            w.put(&p.pin.map(PinV1));
            w.var(u64::from(p.flags.0));
            w.put(&p.group);
            w.put(&p.room);
            w.put(&p.summary);
        };
        let mut bytes = Vec::new();
        {
            let mut w = Writer { buf: &mut bytes };
            w.u8(4);
            v1(&mut w, &p);
            w.put(&ZAt::Top);
            w.put(&None::<Area>);
            w.put(&Vec::<(Text, Value)>::new());
        }
        let op = decode::<SceneOp>(&bytes).expect("an old AddPlacement");
        assert_eq!(
            op,
            SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: p.clone(),
                at: ZAt::Top,
                area: None,
                settings: Vec::new()
            }))
        );
        let mut bytes = Vec::new();
        {
            let mut w = Writer { buf: &mut bytes };
            w.u8(5);
            w.put(&Some(PinV1(Pin {
                anchor: [0.5, 0.5],
                offset: [0.0, 0.0],
                scale: 2.0,
            })));
        }
        assert_eq!(
            decode::<PlacementValue>(&bytes),
            Ok(PlacementValue::Pin(Some(Pin {
                anchor: [0.5, 0.5],
                offset: [0.0, 0.0],
                scale: 2.0
            })))
        );
        p.pin = Some(Pin {
            anchor: [0.0, 1.0],
            offset: [16.0, -64.0],
            scale: 1.0,
        });
        p.visibility = Visibility::Reveal {
            trigger: Pid(6),
            hide_ms: 800,
        };
        p.layer = 2;
        assert_eq!(decode::<Placement>(&encode(&p)), Ok(p));
    }

    #[test]
    fn an_unknown_op_keeps_its_entry_header() {
        let entry = Entry {
            seq: 42,
            time_ms: 7,
            group: 3,
            end: true,
            op: SceneOp::RemovePlacement(Pid(9)),
        };
        let mut bytes = encode(&entry);
        let tag_at = bytes.len() - 17;
        bytes[tag_at] = 200;
        let (seq, _, group, end, op) = Entry::decode_parts(&bytes).expect("header");
        assert_eq!((seq, group, end), (42, 3, true));
        assert_eq!(
            op,
            Err(DecodeError::Tag {
                what: "op",
                tag: 200
            })
        );
    }

    #[test]
    fn a_damaged_count_cannot_allocate() {
        let mut bytes = Vec::new();
        let mut w = Writer { buf: &mut bytes };
        w.var(u64::MAX >> 1);
        assert_eq!(decode::<Vec<Pid>>(&bytes), Err(DecodeError::Length));
    }
}
