//! Display magnification on the display plane (H-27; the Stage's DS-125).
//!
//! A magnified output shows a part of its picture enlarged. Nothing is composed differently: the
//! primary plane's source rectangle (`SRC_X`, `SRC_Y`, `SRC_W`, `SRC_H`) is set to the part, its
//! rectangle on the CRTC stays the whole mode, and the display hardware scales. The part is kept
//! around the pointer's hot spot and inside the picture (`lince_stage::host::magnify::source`),
//! and the cursor plane, which is not scaled, is put where the hot spot shows.
//!
//! - **A factor is taken only after the kernel checked it**: a test-only commit of the source
//!   rectangle. Hardware that cannot scale its primary plane that far refuses there, and nothing
//!   was committed.
//! - **Every commit of a magnified output carries the part** (four properties): a frame, the
//!   host's own cursor commit and the Stage's cursor-only commit. A mode set puts the whole
//!   picture back on the plane; the next frame carries the part again.
//! - **No plane step while magnified**: a program's buffer on a plane of its own would not be
//!   enlarged with the rest (`Host::plan_planes` is given no candidates).
//! - **Not done:** a touch or a tablet point on a magnified display is not mapped back into the
//!   picture (`magnify::pictured` is the arithmetic); the cursor's image is not enlarged.
//!
//! Never run: the owner's real Park session is its first run (`HANDOFF.md`, "Never run").

use super::DrmHost;
use super::slot::{Slot, SlotState};
use crate::kms::commit::{AtomicRequest, CommitFlags, CursorPlane};
use lince_stage::host::{OutputId, magnify};

/// One output's magnification.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Magnify {
    /// 1 to 4; 1 shows the whole picture.
    pub factor: f32,
    /// The part of the picture the primary plane shows: x, y, width, height in buffer px.
    pub source: [u32; 4],
}

impl Magnify {
    /// `factor` on a picture of `size` px, around `pointer` (the hot spot in buffer px), or
    /// around the picture's middle while the pointer is elsewhere.
    pub fn new(factor: f32, size: (u32, u32), pointer: Option<[f64; 2]>) -> Magnify {
        let middle = [f64::from(size.0) * 0.5, f64::from(size.1) * 0.5];
        Magnify {
            factor,
            source: magnify::source([size.0, size.1], factor, pointer.unwrap_or(middle)),
        }
    }

    /// The part follows the pointer; with the pointer on another output it stays where it was,
    /// unless the picture changed size under it (another mode): then it is the part around the
    /// new picture's middle, so no commit ever names a part outside its framebuffer.
    pub fn follow(&mut self, size: (u32, u32), pointer: Option<[f64; 2]>) {
        match pointer {
            Some(at) => self.source = magnify::source([size.0, size.1], self.factor, at),
            None => {
                let inside = self.source[0]
                    .checked_add(self.source[2])
                    .is_some_and(|right| right <= size.0)
                    && self.source[1]
                        .checked_add(self.source[3])
                        .is_some_and(|bottom| bottom <= size.1);
                let whole = (self.source[2], self.source[3]) == size;
                if !inside || (self.factor <= magnify::MINIMUM && !whole) {
                    *self = Magnify::new(self.factor, size, None);
                }
            }
        }
    }

    /// Where the cursor plane goes on the display: its hot spot (`hotspot`, in the image's px)
    /// where the picture's point under it shows. The image keeps its size.
    pub fn cursor(&self, plane: CursorPlane, hotspot: [i32; 2], size: (u32, u32)) -> CursorPlane {
        match plane {
            CursorPlane::Show {
                fb,
                pos,
                size: image,
            } => {
                let hot = [
                    f64::from(pos[0].saturating_add(hotspot[0])),
                    f64::from(pos[1].saturating_add(hotspot[1])),
                ];
                let shown = magnify::displayed(hot, self.source, [size.0, size.1]);
                let place = |v: f64, hot: i32| {
                    (v.floor().clamp(-1_073_741_824.0, 1_073_741_824.0) as i32).saturating_sub(hot)
                };
                CursorPlane::Show {
                    fb,
                    pos: [place(shown[0], hotspot[0]), place(shown[1], hotspot[1])],
                    size: image,
                }
            }
            CursorPlane::Hide => CursorPlane::Hide,
        }
    }
}

impl Slot {
    /// The pointer's hot spot on this output, in buffer px, while its cursor is shown here.
    pub fn hot_spot(&self) -> Option<[f64; 2]> {
        self.cursor.want.map(|corner| {
            [
                f64::from(corner[0].saturating_add(self.cursor.hotspot[0])),
                f64::from(corner[1].saturating_add(self.cursor.hotspot[1])),
            ]
        })
    }

    /// Whether the output shows a part of its picture enlarged.
    pub fn magnified(&self) -> bool {
        self.magnify.is_some_and(|m| m.factor > magnify::MINIMUM)
    }

    /// The primary plane's part of the picture, for a commit of an output that was given a
    /// magnification: the part follows the pointer first. Nothing for an output never given one.
    pub fn source_entries(&mut self, req: &mut AtomicRequest) {
        let (size, pointer) = (self.picture(), self.hot_spot());
        if let Some(m) = self.magnify.as_mut() {
            m.follow(size, pointer);
            req.plane_source(&self.props.primary, m.source);
        }
        self.asked.entries(&self.props, req);
    }

    /// The cursor plane as a commit carries it now: where [`crate::cursor::Cursor::plane`] says,
    /// or, on a magnified output, where its hot spot shows, with the part that goes with it.
    pub fn cursor_entries(&mut self, req: &mut AtomicRequest) {
        self.source_entries(req);
        let plane = self.cursor.plane();
        let plane = match &self.magnify {
            Some(m) => m.cursor(plane, self.cursor.hotspot, self.picture()),
            None => plane,
        };
        let plane = self.asked.cursor(plane, self.size(), self.cursor.image);
        req.cursor(&self.props, plane);
    }
}

impl DrmHost {
    /// Takes a magnification for output `o` once the kernel has checked the plane showing the
    /// part (H-27). `Err` says why not; nothing was committed and the output shows what it did.
    pub(super) fn magnify_output(&mut self, o: OutputId, factor: f32) -> Result<(), String> {
        if !magnify::valid(factor) {
            return Err(format!(
                "A display is magnified between {} and {} times.",
                magnify::MINIMUM,
                magnify::MAXIMUM
            ));
        }
        let active = self.active;
        let dev = self.dev.clone();
        let Some(slot) = self.slots.get_mut(o) else {
            return Err("This display is not connected.".into());
        };
        if !active || slot.state != SlotState::Active {
            return Err(format!(
                "{} shows nothing now: try again when it does.",
                slot.name
            ));
        }
        let wanted = Magnify::new(factor, slot.picture(), slot.hot_spot());
        if factor > magnify::MINIMUM {
            let mut req = AtomicRequest::new();
            req.plane_source(&slot.props.primary, wanted.source);
            if let Err(e) = dev.commit(
                &req,
                CommitFlags {
                    test_only: true,
                    ..CommitFlags::default()
                },
            ) {
                return Err(format!(
                    "{} cannot be magnified {factor} times: its display plane does not scale that far ({e}).",
                    slot.name
                ));
            }
        }
        slot.magnify = Some(wanted);
        slot.cursor.forget();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_part_follows_the_pointer_and_stays_while_it_is_elsewhere() {
        let mut m = Magnify::new(2.0, (1920, 1080), None);
        assert_eq!(m.source, [480, 270, 960, 540]);
        m.follow((1920, 1080), Some([0.0, 0.0]));
        assert_eq!(m.source, [0, 0, 960, 540]);
        m.follow((1920, 1080), None);
        assert_eq!(m.source, [0, 0, 960, 540]);
        let mut plain = Magnify::new(1.0, (1920, 1080), Some([10.0, 10.0]));
        plain.follow((1920, 1080), Some([1900.0, 1000.0]));
        assert_eq!(plain.source, [0, 0, 1920, 1080]);
    }

    #[test]
    fn the_cursor_plane_goes_where_its_hot_spot_shows() {
        let m = Magnify {
            factor: 2.0,
            source: [480, 270, 960, 540],
        };
        let plane = CursorPlane::Show {
            fb: 7,
            pos: [960 - 4, 540 - 2],
            size: [64, 64],
        };
        assert_eq!(
            m.cursor(plane, [4, 2], (1920, 1080)),
            CursorPlane::Show {
                fb: 7,
                pos: [960 - 4, 540 - 2],
                size: [64, 64]
            }
        );
        let plane = CursorPlane::Show {
            fb: 7,
            pos: [480 - 4, 270 - 2],
            size: [64, 64],
        };
        assert_eq!(
            m.cursor(plane, [4, 2], (1920, 1080)),
            CursorPlane::Show {
                fb: 7,
                pos: [-4, -2],
                size: [64, 64]
            }
        );
        assert_eq!(
            m.cursor(CursorPlane::Hide, [4, 2], (1920, 1080)),
            CursorPlane::Hide
        );
        let plain = Magnify::new(1.0, (1920, 1080), None);
        let plane = CursorPlane::Show {
            fb: 7,
            pos: [100, 200],
            size: [64, 64],
        };
        assert_eq!(plain.cursor(plane, [4, 2], (1920, 1080)), plane);
    }
}
