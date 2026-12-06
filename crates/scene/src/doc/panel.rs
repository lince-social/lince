//! A native panel mounted on a surface (Workspace stage 025: Mounted apps 07.T03, D07.9, D04.4).
//!
//! A Sand or a Record view mounted on a face (stage 022's [`super::Mount`]) is used as a panel:
//! a click on it, cast from the eye through the scene, lands at a point of the panel's plane and
//! is mapped to the panel's own pixels; that click gives it the keyboard focus, keys then edit its
//! content, and Escape (or a click elsewhere) gives the focus back to the canvas. The panel can be
//! resized on its face, unmounted (it then stands where it was: no gravity takes unmounted
//! content) and mounted again. Its content keeps one identity through all of it: the Record it
//! shows and the instance that was started once ([`Content`]), with a lifecycle that counts what
//! happened to it instead of starting it again.
//!
//! D07.9's rules for drawing it: the buffer scale follows the panel's projected pixel density
//! ([`buffer_scale`]); a panel off screen, too far, facing away or occluded gets no frame
//! callbacks, so its program stops drawing ([`callbacks`]); a popup that would leave the panel is
//! moved inside it, or shown flat over the canvas when it is larger than the panel ([`popup`]).

use super::mount::{Mount, mount_at, unapply};
use super::pose::rotate;
use super::surface::{FaceId, Surface};
use super::{DocError, DocOp, Document, Pose};
use crate::ids::{RecordId, SlotId};

/// The smallest and the largest side of a panel, in metres.
pub const MIN_SIDE: f64 = 0.1;
pub const MAX_SIDE: f64 = 4.0;
/// Logical pixels a metre of panel holds at buffer scale one.
pub const PIXELS_PER_METRE: f64 = 1000.0;
/// The buffer scales a client is asked for: quarter steps from a quarter to four.
pub const MIN_BUFFER_SCALE: f64 = 0.25;
pub const MAX_BUFFER_SCALE: f64 = 4.0;
/// The most characters a panel's text holds.
pub const MAX_TEXT: usize = 4096;

/// Who has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Canvas,
    Panel(SlotId),
}

/// A key as a focused panel takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Text(String),
    Backspace,
    Left,
    Right,
    /// Gives the focus back to the canvas.
    Escape,
}

/// Why a panel action was refused.
#[derive(Debug)]
pub enum PanelError {
    /// The placement is not mounted and attached.
    NotMounted,
    /// Keys go to the canvas: the panel does not have the focus.
    NotFocused,
    /// A size outside [`MIN_SIDE`]..=[`MAX_SIDE`], or not finite.
    Size,
    /// The text would pass [`MAX_TEXT`] characters.
    Full,
    Doc(DocError),
    Mount(super::MountError),
}

impl std::fmt::Display for PanelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PanelError::NotMounted => f.write_str("the panel is not mounted on a surface"),
            PanelError::NotFocused => f.write_str("the panel does not have the focus"),
            PanelError::Size => f.write_str("a panel side is between 0.1 and 4 m"),
            PanelError::Full => f.write_str("the panel's text is full"),
            PanelError::Doc(e) => write!(f, "{e:?}"),
            PanelError::Mount(e) => write!(f, "{e}"),
        }
    }
}

/// What has happened to a panel's content: counted, never restarted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lifecycle {
    /// Times the content's instance was started: one for its whole life.
    pub started: u32,
    pub mounted: u32,
    pub unmounted: u32,
    pub focused: u32,
    pub resized: u32,
}

/// A panel's content: the Record it shows, the instance started once, its text and caret, and the
/// panel's size on its face.
#[derive(Clone, Debug, PartialEq)]
pub struct Content {
    pub record: RecordId,
    pub instance: u64,
    pub text: String,
    /// In characters.
    pub caret: usize,
    pub edits: u64,
    /// Width and height on the face, in metres.
    pub size: [f64; 2],
    pub lifecycle: Lifecycle,
}

impl Content {
    /// The content of `record`, started as instance `instance`, on a panel of `size`.
    pub fn start(record: RecordId, instance: u64, size: [f64; 2]) -> Result<Content, PanelError> {
        check_size(size)?;
        Ok(Content {
            record,
            instance,
            text: String::new(),
            caret: 0,
            edits: 0,
            size,
            lifecycle: Lifecycle {
                started: 1,
                ..Lifecycle::default()
            },
        })
    }

    /// The panel's logical pixels.
    pub fn pixels(&self) -> [u32; 2] {
        self.size.map(|m| (m * PIXELS_PER_METRE).round() as u32)
    }

    /// A key for the panel of `slot`, which must have the focus. Returns the focus after it.
    pub fn key(&mut self, focus: Focus, slot: SlotId, key: Key) -> Result<Focus, PanelError> {
        if focus != Focus::Panel(slot) {
            return Err(PanelError::NotFocused);
        }
        let at = byte_at(&self.text, self.caret);
        match key {
            Key::Text(t) => {
                let added = t.chars().filter(|c| !c.is_control()).collect::<String>();
                if self.text.chars().count() + added.chars().count() > MAX_TEXT {
                    return Err(PanelError::Full);
                }
                self.text.insert_str(at, &added);
                self.caret += added.chars().count();
                self.edits = self.edits.saturating_add(1);
            }
            Key::Backspace => {
                if self.caret > 0 {
                    let from = byte_at(&self.text, self.caret - 1);
                    self.text.replace_range(from..at, "");
                    self.caret -= 1;
                    self.edits = self.edits.saturating_add(1);
                }
            }
            Key::Left => self.caret = self.caret.saturating_sub(1),
            Key::Right => self.caret = (self.caret + 1).min(self.text.chars().count()),
            Key::Escape => return Ok(Focus::Canvas),
        }
        Ok(focus)
    }

    /// A new size on the face; the content and its identity stay.
    pub fn resize(&mut self, size: [f64; 2]) -> Result<(), PanelError> {
        check_size(size)?;
        if size != self.size {
            self.size = size;
            self.lifecycle.resized = self.lifecycle.resized.saturating_add(1);
        }
        Ok(())
    }

    /// The content's byte form: what the Record's view keeps between sessions.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(1u8);
        out.extend_from_slice(&self.record.0.0.to_le_bytes());
        out.extend_from_slice(&self.instance.to_le_bytes());
        out.extend_from_slice(&(self.caret as u64).to_le_bytes());
        out.extend_from_slice(&self.edits.to_le_bytes());
        for m in self.size {
            out.extend_from_slice(&m.to_bits().to_le_bytes());
        }
        let l = self.lifecycle;
        for v in [l.started, l.mounted, l.unmounted, l.focused, l.resized] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&(self.text.len() as u64).to_le_bytes());
        out.extend_from_slice(self.text.as_bytes());
        out
    }

    /// Reads [`Content::encode`]'s form.
    pub fn decode(bytes: &[u8]) -> Option<Content> {
        let mut r = Bytes { bytes, at: 0 };
        if r.array::<1>()? != [1u8] {
            return None;
        }
        let record = RecordId(crate::pid::Pid(u128::from_le_bytes(r.array()?)));
        let instance = u64::from_le_bytes(r.array()?);
        let caret = usize::try_from(u64::from_le_bytes(r.array()?)).ok()?;
        let edits = u64::from_le_bytes(r.array()?);
        let width = f64::from_bits(u64::from_le_bytes(r.array()?));
        let height = f64::from_bits(u64::from_le_bytes(r.array()?));
        let mut counts = [0u32; 5];
        for c in &mut counts {
            *c = u32::from_le_bytes(r.array()?);
        }
        let n = usize::try_from(u64::from_le_bytes(r.array()?)).ok()?;
        let text = String::from_utf8(r.take(n)?.to_vec()).ok()?;
        let size = [width, height];
        if r.at != bytes.len() || caret > text.chars().count() || check_size(size).is_err() {
            return None;
        }
        Some(Content {
            record,
            instance,
            text,
            caret,
            edits,
            size,
            lifecycle: Lifecycle {
                started: counts[0],
                mounted: counts[1],
                unmounted: counts[2],
                focused: counts[3],
                resized: counts[4],
            },
        })
    }
}

/// A cursor over a content's bytes.
struct Bytes<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let bytes: &'a [u8] = self.bytes;
        let out = bytes.get(self.at..end)?;
        self.at = end;
        Some(out)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
}

fn byte_at(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(i, _)| i)
}

fn check_size(size: [f64; 2]) -> Result<(), PanelError> {
    if size
        .iter()
        .all(|s| s.is_finite() && (MIN_SIDE..=MAX_SIDE).contains(s))
    {
        Ok(())
    } else {
        Err(PanelError::Size)
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// The pose of the panel of `slot` in the root frame: it must be mounted and attached.
pub fn panel_pose(doc: &Document, slot: SlotId) -> Result<Pose, PanelError> {
    let placement = doc
        .placements
        .get(&slot)
        .ok_or(PanelError::Doc(DocError::Missing(slot.pid())))?;
    match placement.mount {
        Some(Mount { attached: true, .. }) => doc.frame(slot).map_err(PanelError::Doc),
        _ => Err(PanelError::NotMounted),
    }
}

/// Where a ray from `origin` along `direction` (root frame) meets the panel of `slot` with
/// `size`: the point in the panel's logical pixels, from its top left; `None` when it misses.
pub fn hit(
    doc: &Document,
    slot: SlotId,
    size: [f64; 2],
    origin: [f64; 3],
    direction: [f64; 3],
) -> Result<Option<[f64; 2]>, PanelError> {
    let pose = panel_pose(doc, slot)?;
    let o = unapply(&pose, origin);
    let tip = unapply(
        &pose,
        [
            origin[0] + direction[0],
            origin[1] + direction[1],
            origin[2] + direction[2],
        ],
    );
    let d = sub(tip, o);
    if d[2].abs() < 1e-12 {
        return Ok(None);
    }
    let t = -o[2] / d[2];
    if t <= 0.0 {
        return Ok(None);
    }
    let (x, y) = (o[0] + d[0] * t, o[1] + d[1] * t);
    let (hw, hh) = (size[0] / 2.0, size[1] / 2.0);
    if x.abs() > hw || y.abs() > hh {
        return Ok(None);
    }
    Ok(Some([
        (x + hw) * PIXELS_PER_METRE,
        (hh - y) * PIXELS_PER_METRE,
    ]))
}

/// A click: on the panel it takes the focus (counted in the content's lifecycle when it changes),
/// elsewhere the canvas has it. Returns the focus and the point on the panel.
pub fn click(
    doc: &Document,
    slot: SlotId,
    content: &mut Content,
    focus: Focus,
    origin: [f64; 3],
    direction: [f64; 3],
) -> Result<(Focus, Option<[f64; 2]>), PanelError> {
    match hit(doc, slot, content.size, origin, direction)? {
        Some(at) => {
            if focus != Focus::Panel(slot) {
                content.lifecycle.focused = content.lifecycle.focused.saturating_add(1);
            }
            Ok((Focus::Panel(slot), Some(at)))
        }
        None => Ok((Focus::Canvas, None)),
    }
}

/// What an unmounted panel's body does: it stands where it was. No gravity takes unmounted
/// content (07.T03's explicit body policy).
pub const UNMOUNTED_BODY: &str = "stays where it was, without gravity";

/// The ops that unmount the panel of `slot` and leave it standing where it was: its pose set to
/// where the mount held it, then the mount cleared. One edit.
pub fn unmount(
    doc: &Document,
    slot: SlotId,
    content: &mut Content,
) -> Result<Vec<DocOp>, PanelError> {
    let pose = panel_pose(doc, slot)?;
    let placement = &doc.placements[&slot];
    content.lifecycle.unmounted = content.lifecycle.unmounted.saturating_add(1);
    Ok(vec![
        DocOp::Move {
            slot,
            from: placement.pose,
            to: pose,
        },
        DocOp::Mount {
            slot,
            from: placement.mount,
            to: None,
        },
    ])
}

/// The op that mounts the panel of `slot` again on face `face` of `support`, where it stands.
pub fn remount(
    doc: &Document,
    slot: SlotId,
    support: SlotId,
    surface: &Surface,
    face: FaceId,
    content: &mut Content,
) -> Result<DocOp, PanelError> {
    let placement = doc
        .placements
        .get(&slot)
        .ok_or(PanelError::Doc(DocError::Missing(slot.pid())))?;
    let here = doc.frame(slot).map_err(PanelError::Doc)?;
    let mount = mount_at(doc, &here, support, surface, face).map_err(PanelError::Mount)?;
    content.lifecycle.mounted = content.lifecycle.mounted.saturating_add(1);
    Ok(DocOp::Mount {
        slot,
        from: placement.mount,
        to: Some(mount),
    })
}

/// The buffer scale to ask the panel's client for (D07.9): its projected pixel density seen from
/// `eye` with a focal length of `focal_px` pixels, in quarter steps between a quarter and four.
pub fn buffer_scale(panel: &Pose, eye: [f64; 3], focal_px: f64) -> f64 {
    let to_eye = sub(eye, panel.metres());
    let distance = length(to_eye).max(1e-6);
    let normal = rotate(panel.rotation, [0.0, 0.0, 1.0]);
    let facing = (dot(normal, to_eye) / distance).abs().max(0.05);
    let density = focal_px * facing / distance;
    let scale = (density / PIXELS_PER_METRE * 4.0).round() / 4.0;
    scale.clamp(MIN_BUFFER_SCALE, MAX_BUFFER_SCALE)
}

/// Whether a panel gets frame callbacks (D07.9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callbacks {
    Run,
    /// Withheld: its program stops drawing.
    OffScreen,
    Distant,
    FacingAway,
    Occluded,
}

/// The view a panel is judged from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    pub at: [f64; 3],
    /// Unit.
    pub forward: [f64; 3],
    /// Half the field of view, in degrees.
    pub half_fov: f64,
    /// Beyond this, in metres, panels are distant.
    pub far: f64,
}

/// Whether the panel at `panel` with `size` gets frame callbacks seen from `eye`; `occluded`
/// is the scene's answer for its centre.
pub fn callbacks(panel: &Pose, size: [f64; 2], eye: &Eye, occluded: bool) -> Callbacks {
    let to_panel = sub(panel.metres(), eye.at);
    let distance = length(to_panel);
    if distance > eye.far {
        return Callbacks::Distant;
    }
    let normal = rotate(panel.rotation, [0.0, 0.0, 1.0]);
    if dot(normal, to_panel) >= 0.0 {
        return Callbacks::FacingAway;
    }
    // The panel's bounding sphere against the view cone.
    let radius = (size[0] * size[0] + size[1] * size[1]).sqrt() / 2.0;
    let along = dot(to_panel, eye.forward);
    let angle = (along / distance.max(1e-9)).clamp(-1.0, 1.0).acos();
    let margin = (radius / distance.max(1e-9)).min(1.0).asin();
    if along <= -radius || angle - margin > eye.half_fov.to_radians() {
        return Callbacks::OffScreen;
    }
    if occluded {
        return Callbacks::Occluded;
    }
    Callbacks::Run
}

/// Where a popup goes (D07.9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popup {
    /// Inside the panel where it asked.
    Inside { at: [i64; 2] },
    /// It would leave the panel: moved inside it.
    Moved { at: [i64; 2] },
    /// Larger than the panel: shown flat over the canvas, at the panel's projection of `at`.
    Overlay { at: [i64; 2] },
}

/// Where a popup of `size` asked at `at` (panel pixels, from the top left) goes on a panel of
/// `panel` pixels.
pub fn popup(panel: [u32; 2], at: [i64; 2], size: [u32; 2]) -> Popup {
    if size[0] > panel[0] || size[1] > panel[1] {
        return Popup::Overlay { at };
    }
    let fit = |i: usize| {
        let max = i64::from(panel[i]) - i64::from(size[i]);
        at[i].clamp(0, max)
    };
    let moved = [fit(0), fit(1)];
    if moved == at {
        Popup::Inside { at }
    } else {
        Popup::Moved { at: moved }
    }
}

#[cfg(test)]
mod tests;
