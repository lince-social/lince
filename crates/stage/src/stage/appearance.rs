//! The user's window and canvas appearance on the Stage (render's DR-91; the edit panel's
//! "Shadow radius", "Background blur radius" and "Appearance fade", EM46): where the three values
//! are kept, and the appearance fade drawn from the third.
//!
//! - **The values.** The Program gives them with [`Stage::set_appearance`] when they are read and
//!   whenever the user changes one; [`Stage::appearance`] is where the Stage's passes read them.
//!   The shadow radius is read by the shadow stream (`stage::overlay`, render's DR-103) and the
//!   blur radius by the backdrop blur (`stage::compose`'s `backdrop`, render's DR-112), each
//!   behind its own gate: with the gates closed the two radii are kept and nothing reads them.
//! - **The fade.** A placement that appears (a native item, a mapped window) goes from transparent
//!   to opaque over the fade's time; one that takes the keyboard focus goes from 0.85 to 1. It is
//!   the placement's root opacity, written while a fade runs and at no other time: no prim is
//!   encoded again. A fade of 0 ms, reduced motion or effects switched off: no fade, every
//!   placement opaque at once.
//! - **Nothing at rest.** With no fade set, one branch a turn. With one set and nothing fading,
//!   one comparison of the focus a turn. While a placement fades, its root is written at most
//!   once every [`STEP_NS`], woken by one more deadline of the input tick
//!   (`Stage::input_deadline`), as the turning nodes are (shell's DS-94).
//!
//! **Gated** (`lince_wire::unvalidated`, path `appearance-fade`): a root opacity below 1 was never
//! drawn by a run of the Stage (every placement's has always been 1), so the fade writes none
//! unless the gate is open. Validate on lavapipe (validation and GPU-assisted validation) before
//! first real-GPU use. With the gate off the values are kept and every placement stays opaque.

use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, Row, pl_flags};
use crate::stage::Stage;
use crate::time::{Ns, now_ns};

/// The longest appearance fade, ms (the edit panel's range).
pub const FADE_MS_MAX: u16 = 200;
/// The largest shadow radius, logical px.
pub const SHADOW_RADIUS_MAX: f32 = 32.0;
/// The largest background blur radius, logical px.
pub const BLUR_RADIUS_MAX: f32 = 24.0;
/// The opacity a placement that takes the focus starts its fade from.
pub const FOCUS_FROM: f32 = 0.85;
/// The least time between two writes of a fading placement's root.
pub const STEP_NS: Ns = 8_000_000;
/// The most placements fading at once; one that appears beyond them is opaque at once (a
/// workspace of thousands of items opening needs no thousand root writes a step).
pub const MOST_FADES: usize = 256;

/// The user's window and canvas appearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppearanceSettings {
    /// The radius of the shadow under items and windows, logical px: 0 to [`SHADOW_RADIUS_MAX`].
    pub shadow_radius: f32,
    /// The radius of the blur behind translucent items, logical px: 0 to [`BLUR_RADIUS_MAX`].
    pub blur_radius: f32,
    /// How long a placement takes to appear, ms: 0 (at once) to [`FADE_MS_MAX`].
    pub fade_ms: u16,
    /// Whether motion is allowed: false with reduced motion or with effects switched off, and
    /// then nothing fades whatever `fade_ms` is.
    pub motion: bool,
}

impl Default for AppearanceSettings {
    /// The product's defaults: a 12 px shadow, no blur, no fade.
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
    /// Whether every value is inside its range.
    pub fn valid(&self) -> bool {
        self.shadow_radius.is_finite()
            && (0.0..=SHADOW_RADIUS_MAX).contains(&self.shadow_radius)
            && self.blur_radius.is_finite()
            && (0.0..=BLUR_RADIUS_MAX).contains(&self.blur_radius)
            && self.fade_ms <= FADE_MS_MAX
    }

    /// The fade's time in ns, 0 when nothing fades.
    fn fade_ns(&self) -> Ns {
        if self.motion && self.fade_ms > 0 {
            Ns::from(self.fade_ms.min(FADE_MS_MAX)) * 1_000_000
        } else {
            0
        }
    }
}

/// A placement fading in.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fade {
    row: Row,
    started: Ns,
    /// The opacity at `started`.
    from: f32,
}

/// The opacity of a fade from `from` that started at `started`, at `now`, over `duration` ns;
/// `None` once it is over.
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

/// The appearance settings and the fades under way.
#[derive(Debug, Default)]
pub(crate) struct Appearance {
    settings: AppearanceSettings,
    fades: Vec<Fade>,
    /// The placement that had the keyboard focus at the last look.
    focused: Option<Row>,
    /// When the fades are looked at next: one of the input tick's deadlines. `None` at rest.
    pub(crate) next: Option<Ns>,
    /// Root writes made for fades so far (tests, measurements).
    pub(crate) writes: u64,
}

impl Appearance {
    /// Whether placements fade in this run: a fade is set, motion is allowed and the gate of
    /// unvalidated GPU paths is open.
    fn fading(&self) -> bool {
        self.settings.fade_ns() > 0
            && lince_wire::unvalidated::allows(lince_wire::unvalidated::path::APPEARANCE_FADE)
    }
}

impl<H: Host> Stage<H> {
    /// Takes the user's appearance settings (the Program: at start and at each change). Values
    /// outside their ranges are refused and the old ones kept. A fade switched off ends the fades
    /// under way: every placement is opaque at once.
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

    /// The user's appearance settings: what the shadow and blur passes read.
    pub fn appearance(&self) -> AppearanceSettings {
        self.appearance.settings
    }

    /// Root writes made for fades so far.
    pub fn appearance_fade_writes(&self) -> u64 {
        self.appearance.writes
    }

    /// A placement appeared (a native item was added, a window was mapped): it fades in when a
    /// fade is set. Called once per new row, right after its first root write.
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

    /// Looks at the fades: starts the focus fade of a placement that took the keyboard, writes
    /// the opacity of each placement whose fade is under way, ends those that are over. Whether
    /// anything was written (damage to arm). Called at the end of `on_mail`, in every turn: one
    /// branch while no fade is set.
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

    /// Ends every fade: each fading placement is opaque.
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

    /// Writes a placement's opacity into its root and damages it; false when it already had it.
    fn write_row_opacity(&mut self, row: Row, opacity: f32) -> bool {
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
