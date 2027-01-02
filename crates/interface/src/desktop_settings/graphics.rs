use super::Installed;
use crate::desktop;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::{
    dropdown::{DropdownDef, dropdown},
    look,
};
use lince_desktop_settings::ui;
use lince_stage::stage::spatial::ViewQuality;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Resolution {
    #[default]
    Adaptive,
    Native,
    NativeLight,
    Percent85,
    Percent70,
    Percent50,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Samples {
    #[default]
    Auto,
    Off,
    Two,
    Four,
    Eight,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Cadence {
    #[default]
    Display,
    Half,
    Third,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Graphics {
    resolution: Resolution,
    samples: Samples,
    cadence: Cadence,
}

impl Graphics {
    pub(crate) fn divisor(self) -> u8 {
        match self.cadence {
            Cadence::Display => 1,
            Cadence::Half => 2,
            Cadence::Third => 3,
        }
    }

    pub(crate) fn tier(self) -> Option<usize> {
        match self.resolution {
            Resolution::Adaptive => None,
            Resolution::Native => Some(0),
            Resolution::NativeLight => Some(1),
            Resolution::Percent85 => Some(2),
            Resolution::Percent70 => Some(3),
            Resolution::Percent50 => Some(4),
        }
    }

    pub(crate) fn msaa(self) -> Option<u8> {
        match self.samples {
            Samples::Auto => None,
            Samples::Off => Some(1),
            Samples::Two => Some(2),
            Samples::Four => Some(4),
            Samples::Eight => Some(8),
        }
    }
}

const PRESETS: &[(&str, Graphics)] = &[
    (
        "Economy",
        Graphics {
            resolution: Resolution::Percent70,
            samples: Samples::Off,
            cadence: Cadence::Half,
        },
    ),
    (
        "Balanced",
        Graphics {
            resolution: Resolution::Adaptive,
            samples: Samples::Auto,
            cadence: Cadence::Display,
        },
    ),
    (
        "Quality",
        Graphics {
            resolution: Resolution::Native,
            samples: Samples::Four,
            cadence: Cadence::Display,
        },
    ),
    (
        "Ultra",
        Graphics {
            resolution: Resolution::Native,
            samples: Samples::Eight,
            cadence: Cadence::Display,
        },
    ),
];

const RESOLUTIONS: &[(&str, Resolution)] = &[
    ("Adaptive", Resolution::Adaptive),
    ("100% · Full", Resolution::Native),
    ("100% · Lighter shadows", Resolution::NativeLight),
    ("85%", Resolution::Percent85),
    ("70%", Resolution::Percent70),
    ("50%", Resolution::Percent50),
];

const SAMPLES: &[(&str, Samples)] = &[
    ("Automatic", Samples::Auto),
    ("Off", Samples::Off),
    ("2× MSAA", Samples::Two),
    ("4× MSAA", Samples::Four),
    ("8× MSAA", Samples::Eight),
];

const RATES: &[(&str, Cadence)] = &[
    ("Display rate", Cadence::Display),
    ("Half rate", Cadence::Half),
    ("One third", Cadence::Third),
];

fn choose<T: Copy + Eq + 'static>(
    w: &mut World,
    parent: NodeIdx,
    signal: Signal<Graphics>,
    name: &'static str,
    options: &'static [(&'static str, T)],
    read: fn(Graphics) -> T,
    write: fn(&mut Graphics, T),
) {
    look::label(w, parent, look::BODY, look::INK, name);
    dropdown(
        w,
        parent,
        DropdownDef {
            name,
            placeholder: "Custom",
        },
        move |_| options.iter().map(|&(name, _)| Arc::from(name)).collect(),
        move |w| {
            let current = read(w.get(signal));
            options.iter().position(|&(_, value)| value == current)
        },
        move |w, index| {
            if let Some(&(_, value)) = options.get(index)
                && let Some(mut current) = w.peek(signal)
            {
                write(&mut current, value);
                w.set(signal, current);
            }
        },
    );
}

fn effective(views: Vec<ViewQuality>) -> Arc<str> {
    if views.is_empty() {
        return "Open a 3D workspace to check its rendering quality.".into();
    }
    let mut lines = Vec::new();
    for view in views.iter().take(8) {
        let kind = if view.portal { "Portal" } else { "View" };
        let target = match view.scale {
            Some(percent) => format!("{kind} {} · {percent}%", view.view),
            None => format!("Canvas layer {}", view.view),
        };
        let Some(([width, height], samples)) = view.render else {
            lines.push(format!("{target} · Waiting for a frame"));
            continue;
        };
        let aa = if samples == 1 {
            "MSAA off".to_owned()
        } else {
            format!("{samples}× MSAA")
        };
        lines.push(format!("{target} · {aa} · {width}×{height}"));
    }
    if views.len() > lines.len() {
        lines.push(format!("+{} more", views.len() - lines.len()));
    }
    lines.join("\n").into()
}

#[derive(Clone, Copy)]
pub(super) struct Controls {
    expanded: Signal<bool>,
    startup: Graphics,
    draft: Signal<Graphics>,
    saved: Signal<Graphics>,
    pending: Signal<bool>,
    notice: Signal<Arc<str>>,
    report: Signal<Arc<str>>,
}

impl Controls {
    pub(super) fn new(w: &mut World) -> Self {
        let startup = desktop::graphics(w);
        Self {
            expanded: w.signal(false),
            startup,
            draft: w.signal(startup),
            saved: w.signal(startup),
            pending: w.signal(false),
            notice: w.signal(Arc::from("")),
            report: w.signal(Arc::from("")),
        }
    }

    pub(super) fn page(self, w: &mut World, parent: NodeIdx) {
        ui::accordion(w, parent, "Graphics", self.expanded, move |w, body| {
            choose(
                w,
                body,
                self.draft,
                "Quality preset",
                PRESETS,
                |g| g,
                |g, value| *g = value,
            );
            choose(
                w,
                body,
                self.draft,
                "World resolution",
                RESOLUTIONS,
                |g| g.resolution,
                |g, value| g.resolution = value,
            );
            choose(
                w,
                body,
                self.draft,
                "Edge smoothing",
                SAMPLES,
                |g| g.samples,
                |g, value| g.samples = value,
            );
            choose(
                w,
                body,
                self.draft,
                "Continuous 3D motion",
                RATES,
                |g| g.cadence,
                |g, value| g.cadence = value,
            );
            ui::note(
                w,
                body,
                "At 60 Hz these rates target 60, 30 or 20 FPS. Other apps and captures can request extra frames.",
            );
            ui::note(
                w,
                body,
                "Adaptive can reduce detail and automatic smoothing during motion. Fixed resolutions also apply inside portals. Text and controls keep their display resolution.",
            );
            ui::note(
                w,
                body,
                "Restart Lince after changing MSAA. The GPU can use fewer samples than requested.",
            );
            let row = look::row(w, body, 8.);
            look::button(w, row, "Apply graphics", move |w| self.save(w));
            look::button(w, row, "Reset graphics", move |w| {
                w.set(self.draft, Graphics::default());
                self.save(w);
            });
            look::status(w, body, "Graphics settings", move |w| {
                let saved = w.get(self.saved);
                let message = w.get(self.notice);
                if w.get(self.pending) {
                    "Saving graphics…".into()
                } else if !message.is_empty() {
                    message
                } else if w.get(self.draft) != saved {
                    "Unsaved changes".into()
                } else if saved.samples != self.startup.samples {
                    "Saved. Restart Lince to apply edge smoothing.".into()
                } else {
                    "Graphics settings saved".into()
                }
            });
            look::status(w, body, "Active graphics", move |w| w.get(self.report));
            look::button(w, body, "Refresh active views", move |w| {
                self.publish(w, None)
            });
            self.publish(w, None);
        });
    }

    fn publish(self, w: &mut World, apply: Option<Graphics>) {
        let poster = w.poster();
        let ready = w
            .ext::<Installed>()
            .and_then(|me| me.adder.clone())
            .is_some_and(|adder| {
                adder.desktop(Box::new(move |stage| {
                    let report = effective(stage.graphics(apply));
                    poster.post(move |w| w.set(self.report, report));
                }))
            });
        if !ready {
            w.set(
                self.report,
                "No live renderer. Saved settings apply at startup.".into(),
            );
        }
    }

    fn save(self, w: &mut World) {
        if w.peek(self.pending) != Some(false) {
            return;
        }
        let (Some(g), Some(me)) = (w.peek(self.draft), w.ext::<Installed>()) else {
            return;
        };
        w.set(self.pending, true);
        w.set(self.notice, "".into());
        let data = me.data.clone();
        let poster = w.poster();
        let task = std::thread::Builder::new()
            .name("graphics-settings".into())
            .spawn(move || {
                let result = desktop::update(&data, |doc| {
                    doc.insert("graphics".into(), serde_json::json!(g));
                });
                poster.post(move |w| {
                    w.set(self.pending, false);
                    match result {
                        Ok(settings) => {
                            desktop::replace(w, settings);
                            w.set(self.saved, g);
                            self.publish(w, Some(g));
                        }
                        Err(error) => w.set(self.notice, error.into()),
                    }
                });
            });
        if let Err(error) = task {
            w.set(self.pending, false);
            w.set(self.notice, error.to_string().into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphics_round_trip_preserves_other_display_settings() {
        let dir = tempfile::tempdir().unwrap();
        for &(name, g) in PRESETS {
            desktop::update(dir.path(), |doc| {
                doc.insert(
                    "displays".into(),
                    serde_json::json!({"panel": {"magnification": 1.5}}),
                );
                doc.insert("graphics".into(), serde_json::json!(g));
            })
            .unwrap();
            let (stored, problem) = desktop::Settings::read(dir.path());
            assert_eq!(problem, None);
            assert_eq!(stored.graphics, g, "{name}");
            assert_eq!(
                desktop::document(dir.path()).unwrap()["displays"]["panel"]["magnification"],
                1.5
            );
        }
        assert_eq!(PRESETS[1].1, Graphics::default());
        assert!(desktop::Settings::parse(br#"{"graphics":{"resolution":"unknown"}}"#).is_err());
    }

    #[test]
    fn settings_cover_the_renderer_choices_and_report_fallbacks() {
        for (i, &(_, cadence)) in RATES.iter().enumerate() {
            assert_eq!(
                Graphics {
                    cadence,
                    ..Graphics::default()
                }
                .divisor(),
                i as u8 + 1
            );
        }
        for (i, &(_, resolution)) in RESOLUTIONS.iter().enumerate() {
            let g = Graphics {
                resolution,
                ..Graphics::default()
            };
            assert_eq!(g.tier(), i.checked_sub(1));
        }
        for (&(_, samples), expected) in
            SAMPLES
                .iter()
                .zip([None, Some(1), Some(2), Some(4), Some(8)])
        {
            assert_eq!(
                Graphics {
                    samples,
                    ..Graphics::default()
                }
                .msaa(),
                expected
            );
        }
        let view = ViewQuality {
            view: 3,
            scale: Some(85),
            render: Some(([128, 256], 1)),
            portal: true,
        };
        let layer = ViewQuality {
            view: 7,
            portal: false,
            scale: None,
            render: Some(([1600, 1000], 2)),
        };
        assert_eq!(
            &*effective(vec![view, layer]),
            "Portal 3 · 85% · MSAA off · 128×256\nCanvas layer 7 · 2× MSAA · 1600×1000"
        );
        let waiting = ViewQuality {
            render: None,
            ..layer
        };
        assert_eq!(
            &*effective(vec![waiting]),
            "Canvas layer 7 · Waiting for a frame"
        );
        assert!(effective(vec![layer; 300]).ends_with("+292 more"));
    }
}
