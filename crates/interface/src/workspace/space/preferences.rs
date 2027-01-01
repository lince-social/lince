use super::*;
use lince_wire::scale::SurfaceAlignment;
use nucleus::canvas::declaration::space::Globe;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(in crate::workspace) struct Display {
    automatic: bool,
    city: bool,
    fog: bool,
    detail: u8,
    range: u32,
    buildings: bool,
    tagged_heights: bool,
    labels: bool,
    places: bool,
    symbols: bool,
}

impl Display {
    pub(super) fn read(g: &Globe) -> Self {
        Self {
            automatic: g.automatic,
            city: g.city,
            fog: g.fog,
            detail: g.detail,
            range: g.range,
            buildings: g.buildings,
            tagged_heights: g.tagged_heights,
            labels: g.labels,
            places: g.places,
            symbols: g.symbols,
        }
    }

    pub(super) fn apply(self, g: &mut Globe) {
        g.automatic = self.automatic;
        g.city = self.city;
        g.fog = self.fog;
        g.detail = self.detail;
        g.range = self.range;
        g.buildings = self.buildings;
        g.tagged_heights = self.tagged_heights;
        g.labels = self.labels;
        g.places = self.places;
        g.symbols = self.symbols;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(in crate::workspace) struct Choices {
    pub(super) display: Display,
    pub(super) sensitivity: f64,
    pub(super) speed: f64,
    pub(super) previews: bool,
    alignment: u8,
}

impl Choices {
    fn key(pid: Pid) -> Text {
        format!("earth.view.{}", pid.ulid()).into()
    }

    pub(in crate::workspace) fn read(scene: &Scene, pid: Pid) -> Option<Self> {
        let Value::Text(text) = scene.settings.get(&(Pid::NIL, Self::key(pid)))? else {
            return None;
        };
        if text.len() > 1024 {
            return None;
        }
        let v: Self = serde_json::from_str(text).ok()?;
        ((0.25..=3.).contains(&v.sensitivity)
            && (0.25..=4.).contains(&v.speed)
            && (6..=18).contains(&v.display.detail)
            && (v.display.range == 0 || (500..=100000).contains(&v.display.range))
            && v.alignment <= 2)
            .then_some(v)
    }

    pub(super) fn alignment(self) -> SurfaceAlignment {
        match self.alignment {
            1 => SurfaceAlignment::Ground,
            2 => SurfaceAlignment::Free,
            _ => SurfaceAlignment::Upright,
        }
    }
}

impl Surface {
    pub(super) fn prefer(&self, w: &mut World, update: impl FnOnce(&mut Space)) {
        update(&mut self.data.borrow_mut());
        self.save_choices(w);
        self.refresh(w);
    }

    pub(super) fn save_choices(&self, w: &mut World) {
        let choices = Choices {
            display: Display::read(&self.data.borrow().globe),
            sensitivity: self.sensitivity.get(),
            speed: self.speed.get(),
            previews: self.previews.get(),
            alignment: match self.alignment.get() {
                SurfaceAlignment::Ground => 1,
                SurfaceAlignment::Free => 2,
                SurfaceAlignment::Upright => 0,
            },
        };
        self.display.set(Some(choices.display));
        if self.temporary.get() {
            return;
        }
        let Ok(text) = serde_json::to_string(&choices) else {
            return;
        };
        if !self.adder.record(vec![SceneOp::Setting {
            pid: Pid::NIL,
            key: Choices::key(self.pid),
            value: Some(Value::Text(text.into())),
        }]) {
            w.set(
                self.message,
                "Unable to save personal Earth settings.".into(),
            );
            return;
        }
        if let Some(shared) = w.ext::<Shared>()
            && let Some(ws) = shared
                .feed
                .borrow_mut()
                .workspaces
                .iter_mut()
                .find(|s| s.pid == self.pid)
        {
            ws.earth_choices = Some(choices);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_view_is_scoped_and_cannot_replace_the_authored_floor() {
        let mut scene = Scene::new();
        let pid = Pid::generate();
        let mut globe = Globe::default();
        let mut display = Display::read(&globe);
        display.fog = true;
        display.range = 500;
        let choices = Choices {
            display,
            speed: 1.5,
            sensitivity: 2.,
            alignment: 1,
            previews: false,
        };
        let save = |settings: Choices| SceneOp::Setting {
            pid: Pid::NIL,
            key: Choices::key(pid),
            value: Some(Value::Text(
                serde_json::to_string(&settings).unwrap().into(),
            )),
        };
        scene.apply(&save(choices)).unwrap();
        assert_eq!(Choices::read(&scene, Pid::generate()), None);
        let restored = Choices::read(&scene, pid).unwrap();
        assert_eq!(restored, choices);
        globe.floor_origin = [30., -20.];
        globe.relief = false;
        restored.display.apply(&mut globe);
        assert_eq!(globe.floor_origin, [30., -20.]);
        assert!(!globe.relief && globe.fog && globe.range == 500);
        scene
            .apply(&save(Choices {
                speed: 50.,
                ..choices
            }))
            .unwrap();
        assert_eq!(Choices::read(&scene, pid), None);
    }
}
