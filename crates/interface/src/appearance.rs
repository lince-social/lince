use lince_content::reactive::{RtExt, Signal};
use lince_content::world::World;
use lince_stage::stage::appearance::{
    AppearanceSettings, BLUR_RADIUS_MAX, FADE_MS_MAX, SHADOW_RADIUS_MAX,
};
use lince_workspace::model::Settings;

use crate::adding::Adder;
use crate::desktop_settings::{StageJob, StageSide};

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
