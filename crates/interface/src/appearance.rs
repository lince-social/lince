//! The edit panel's window and canvas appearance on the Stage (EM46; stage DR-91): the shadow
//! radius, the background blur radius and the appearance fade, with reduced motion and the
//! effects switch, carried to the Stage thread when they are read and whenever one changes.
//!
//! The values are the workspace model's settings (`lince_workspace::model::Settings`, saved
//! as scene settings by `workspace`); one Content effect reads them and hands the Stage what
//! changed through the settings' way into the Stage thread (`Adder::desktop`). The Stage keeps
//! them (`Stage::set_appearance`): it draws the appearance fade from the third — behind its gate
//! of unvalidated GPU paths until that is validated — and its shadow and blur passes read the
//! radii (`Stage::appearance`) once they exist.

use lince_content::reactive::{RtExt, Signal};
use lince_content::world::World;
use lince_stage::stage::appearance::{
    AppearanceSettings, BLUR_RADIUS_MAX, FADE_MS_MAX, SHADOW_RADIUS_MAX,
};
use lince_workspace::model::Settings;

use crate::adding::Adder;
use crate::desktop_settings::{StageJob, StageSide};

/// What the Stage keeps of the settings, each value inside the Stage's range: a saved value
/// outside it (a hand-edited scene) is brought to the nearest end, one that is no number to the
/// default. No fade with reduced motion or with effects switched off.
pub fn of(s: &Settings) -> AppearanceSettings {
    let default = AppearanceSettings::default();
    let within = |v: f32, most: f32, or: f32| {
        if v.is_finite() {
            v.clamp(0.0, most)
        } else {
            or
        }
    };
    AppearanceSettings {
        shadow_radius: within(s.shadow_radius, SHADOW_RADIUS_MAX, default.shadow_radius),
        blur_radius: within(s.blur_radius, BLUR_RADIUS_MAX, default.blur_radius),
        fade_ms: u16::try_from(s.fade_ms.min(u32::from(FADE_MS_MAX))).unwrap_or(FADE_MS_MAX),
        motion: s.shader_effects && !s.reduced_motion,
    }
}

/// Keeps the Stage's appearance the model's: given once now, then at each change of one of its
/// values (no other setting sends anything).
pub fn install(w: &mut World, settings: Signal<Settings>, adder: Adder) {
    let root = w.rt.root();
    let mut sent: Option<AppearanceSettings> = None;
    w.within(root, |w| {
        w.effect(move |w| {
            let now = of(&w.get(settings));
            if sent == Some(now) {
                return;
            }
            sent = Some(now);
            let job: StageJob =
                Box::new(move |stage: &mut dyn StageSide| stage.take_appearance(now));
            let _ = adder.desktop(job);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_values_reach_the_stage_inside_its_ranges() {
        let mut s = Settings::default();
        s.shadow_radius = 4.0;
        s.blur_radius = 99.0;
        s.fade_ms = 10_000;
        s.shader_effects = true;
        s.reduced_motion = false;
        let a = of(&s);
        assert_eq!(
            (a.shadow_radius, a.blur_radius, a.fade_ms, a.motion),
            (4.0, BLUR_RADIUS_MAX, FADE_MS_MAX, true)
        );
        assert!(a.valid());
        s.shadow_radius = f32::NAN;
        s.reduced_motion = true;
        let a = of(&s);
        assert_eq!(
            (a.shadow_radius, a.motion),
            (AppearanceSettings::default().shadow_radius, false)
        );
        assert!(a.valid());
    }
}
