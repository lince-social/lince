use super::DrmHost;
use super::slot::{Slot, SlotState};
use crate::kms::commit::{AtomicRequest, CommitFlags, CursorPlane};
use lince_stage::host::{OutputId, magnify};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Magnify {
    pub factor: f32,
    pub source: [u32; 4],
}

impl Magnify {
    pub fn new(factor: f32, size: (u32, u32), pointer: Option<[f64; 2]>) -> Magnify {
        let middle = [f64::from(size.0) * 0.5, f64::from(size.1) * 0.5];
        Magnify {
            factor,
            source: magnify::source([size.0, size.1], factor, pointer.unwrap_or(middle)),
        }
    }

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
    pub fn hot_spot(&self) -> Option<[f64; 2]> {
        self.cursor.want.map(|corner| {
            [
                f64::from(corner[0].saturating_add(self.cursor.hotspot[0])),
                f64::from(corner[1].saturating_add(self.cursor.hotspot[1])),
            ]
        })
    }

    pub fn magnified(&self) -> bool {
        self.magnify.is_some_and(|m| m.factor > magnify::MINIMUM)
    }

    pub fn source_entries(&mut self, req: &mut AtomicRequest) {
        let (size, pointer) = (self.picture(), self.hot_spot());
        if let Some(m) = self.magnify.as_mut() {
            m.follow(size, pointer);
            req.plane_source(&self.props.primary, m.source);
        }
        self.asked.entries(&self.props, req);
    }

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
