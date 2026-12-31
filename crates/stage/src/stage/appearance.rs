use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, Row, pl_flags};
use crate::stage::Stage;
use crate::time::{Ns, now_ns};

pub const FADE_MS_MAX: u16 = 200;
pub const SHADOW_RADIUS_MAX: f32 = 32.0;
pub const BLUR_RADIUS_MAX: f32 = 24.0;
pub const FOCUS_FROM: f32 = 0.85;
pub const STEP_NS: Ns = 8_000_000;
pub const MOST_FADES: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppearanceSettings {
    pub shadow_radius: f32,
    pub blur_radius: f32,
    pub fade_ms: u16,
    pub motion: bool,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        AppearanceSettings {
            shadow_radius: 12.0,
            blur_radius: 0.0,
            fade_ms: 0,
            motion: true,
        }
    }
}

impl AppearanceSettings {
    pub fn valid(&self) -> bool {
        self.shadow_radius.is_finite()
            && (0.0..=SHADOW_RADIUS_MAX).contains(&self.shadow_radius)
            && self.blur_radius.is_finite()
            && (0.0..=BLUR_RADIUS_MAX).contains(&self.blur_radius)
            && self.fade_ms <= FADE_MS_MAX
    }

    fn fade_ns(&self) -> Ns {
        if self.motion && self.fade_ms > 0 {
            Ns::from(self.fade_ms.min(FADE_MS_MAX)) * 1_000_000
        } else {
            0
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Fade {
    row: Row,
    started: Ns,
    from: f32,
}

fn opacity_at(from: f32, started: Ns, now: Ns, duration: Ns) -> Option<f32> {
    if duration == 0 {
        return None;
    }
    let elapsed = now.saturating_sub(started);
    if elapsed >= duration {
        return None;
    }
    let from = if from.is_finite() {
        from.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fraction = (elapsed as f64 / duration as f64) as f32;
    Some((from + (1.0 - from) * fraction).clamp(0.0, 1.0))
}

#[derive(Debug, Default)]
pub(crate) struct Appearance {
    settings: AppearanceSettings,
    fades: Vec<Fade>,
    focused: Option<Row>,
    pub(crate) next: Option<Ns>,
    pub(crate) writes: u64,
}

impl Appearance {
    fn fading(&self) -> bool {
        self.settings.fade_ns() > 0
            && lince_wire::unvalidated::allows(lince_wire::unvalidated::path::APPEARANCE_FADE)
    }
}

impl<H: Host> Stage<H> {
    pub fn set_appearance(&mut self, settings: AppearanceSettings) -> Result<(), String> {
        if !settings.valid() {
            return Err(format!(
                "Appearance out of range: shadow {} (0–{SHADOW_RADIUS_MAX}), blur {} (0–{BLUR_RADIUS_MAX}), fade {} ms (0–{FADE_MS_MAX}).",
                settings.shadow_radius, settings.blur_radius, settings.fade_ms
            ));
        }
        let blur_changed = self.appearance.settings.blur_radius != settings.blur_radius;
        self.appearance.settings = settings;
        if !self.appearance.fading() {
            self.end_fades();
        }
        self.shadows_changed();
        if blur_changed {
            self.blur_changed();
        }
        Ok(())
    }

    pub fn appearance(&self) -> AppearanceSettings {
        self.appearance.settings
    }

    pub fn appearance_fade_writes(&self) -> u64 {
        self.appearance.writes
    }

    pub(crate) fn row_appeared(&mut self, row: Row) {
        if !self.appearance.fading() || self.appearance.fades.len() >= MOST_FADES {
            return;
        }
        let now = now_ns();
        self.appearance.fades.retain(|f| f.row != row);
        self.appearance.fades.push(Fade {
            row,
            started: now,
            from: 0.0,
        });
        self.write_row_opacity(row, 0.0);
        self.appearance.next = Some(now);
    }

    pub(super) fn orbit_opacity(&mut self, row: Row, opacity: f32) {
        self.appearance.fades.retain(|f| f.row != row);
        self.write_row_opacity(row, opacity);
    }

    pub(crate) fn fades_due(&mut self) -> bool {
        if !self.appearance.fading() {
            return false;
        }
        let now = now_ns();
        let duration = self.appearance.settings.fade_ns();
        let focused = match self.seat.router.focus() {
            Target::Native(item) => self.item_row(item),
            Target::Program(window) => self.window_row(window),
            Target::None => None,
        };
        if focused != self.appearance.focused {
            self.appearance.focused = focused;
            if let Some(row) = focused
                && self.shell.placements.flags[row as usize] & pl_flags::ORBIT == 0
                && !self.appearance.fades.iter().any(|f| f.row == row)
                && self.appearance.fades.len() < MOST_FADES
            {
                self.appearance.fades.push(Fade {
                    row,
                    started: now,
                    from: FOCUS_FROM,
                });
            }
        }
        if self.appearance.fades.is_empty() {
            self.appearance.next = None;
            return false;
        }
        if self.appearance.next.is_some_and(|at| at > now) {
            return false;
        }
        let mut wrote = false;
        let mut k = 0;
        while k < self.appearance.fades.len() {
            let fade = self.appearance.fades[k];
            let live = self
                .shell
                .placements
                .flags
                .get(fade.row as usize)
                .is_some_and(|f| f & pl_flags::REMOVED == 0)
                && !matches!(
                    self.shell.placements.content.get(fade.row as usize),
                    None | Some(ContentRef::None)
                );
            if !live {
                self.appearance.fades.swap_remove(k);
                continue;
            }
            match opacity_at(fade.from, fade.started, now, duration) {
                Some(a) => {
                    wrote |= self.write_row_opacity(fade.row, a);
                    k += 1;
                }
                None => {
                    wrote |= self.write_row_opacity(fade.row, 1.0);
                    self.appearance.fades.swap_remove(k);
                }
            }
        }
        self.appearance.next = if self.appearance.fades.is_empty() {
            None
        } else {
            Some(now.saturating_add(STEP_NS))
        };
        wrote
    }

    fn end_fades(&mut self) {
        let fades = std::mem::take(&mut self.appearance.fades);
        for fade in fades {
            if self
                .shell
                .placements
                .flags
                .get(fade.row as usize)
                .is_some_and(|f| f & pl_flags::REMOVED == 0)
            {
                self.write_row_opacity(fade.row, 1.0);
            }
        }
        self.appearance.next = None;
    }

    pub(super) fn write_row_opacity(&mut self, row: Row, opacity: f32) -> bool {
        let Some(o) = self.shell.placements.opacity.get_mut(row as usize) else {
            return false;
        };
        if *o == opacity {
            return false;
        }
        *o = opacity;
        self.tables
            .roots
            .write(row, self.shell.placements.root(row));
        self.shell
            .mark_placements_changed(self.shell.placements.workspace[row as usize]);
        let bounds = self.row_text_bounds(row);
        self.damage_row(row, &bounds);
        if self.shell.placements.flags[row as usize] & pl_flags::ORBIT != 0 {
            super::compose::damage_edges_in(&self.shell, &mut self.outputs, row, self.edge_width);
        }
        self.appearance.writes += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fade_goes_from_its_start_to_opaque_over_its_time_and_then_ends() {
        let d = 100_000_000;
        assert_eq!(opacity_at(0.0, 1_000, 1_000, d), Some(0.0));
        assert_eq!(opacity_at(0.0, 1_000, 1_000 + d / 2, d), Some(0.5));
        assert_eq!(opacity_at(0.0, 1_000, 1_000 + d, d), None);
        assert_eq!(opacity_at(0.0, 1_000, u64::MAX, d), None);
        let half = opacity_at(FOCUS_FROM, 0, d / 2, d).unwrap();
        assert!((half - 0.925).abs() < 1e-6, "{half}");
        assert_eq!(opacity_at(0.25, 5_000, 4_000, d), Some(0.25));
        assert_eq!(opacity_at(0.0, 0, 0, 0), None);
        assert_eq!(opacity_at(f32::NAN, 0, 0, d), Some(0.0));
    }

    #[test]
    fn settings_outside_their_ranges_are_not_valid_and_motion_off_means_no_fade() {
        let ok = AppearanceSettings {
            shadow_radius: 32.0,
            blur_radius: 24.0,
            fade_ms: 200,
            motion: true,
        };
        assert!(ok.valid() && AppearanceSettings::default().valid());
        assert_eq!(ok.fade_ns(), 200_000_000);
        assert_eq!(
            AppearanceSettings {
                motion: false,
                ..ok
            }
            .fade_ns(),
            0
        );
        assert_eq!(AppearanceSettings::default().fade_ns(), 0);
        for bad in [
            AppearanceSettings {
                shadow_radius: 32.5,
                ..ok
            },
            AppearanceSettings {
                shadow_radius: f32::NAN,
                ..ok
            },
            AppearanceSettings {
                blur_radius: -1.0,
                ..ok
            },
            AppearanceSettings { fade_ms: 201, ..ok },
        ] {
            assert!(!bad.valid(), "{bad:?}");
        }
    }
}
