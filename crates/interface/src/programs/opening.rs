use std::collections::HashMap;

use lince_compositor::SurfaceId;
use lince_scene::{Pid, PlacementFlags};
use lince_stage::host::Host;
use lince_stage::stage::Stage;
use nucleus::window_opening::{Dimension, Properties};

use super::Programs;
use crate::opening::{Catalog, Decision, Probe};

#[derive(Debug, Default)]
pub(super) struct Opening {
    catalog: Catalog,
    pending: HashMap<SurfaceId, Decision>,
}

fn sized(properties: &Properties, size: [f32; 2], bounds: Option<[i32; 2]>) -> [f32; 2] {
    let axis = |dimension: Option<Dimension>, current: f32, available: Option<i32>| match (
        dimension, available,
    ) {
        (Some(Dimension::Pixels(_)), _) | (Some(Dimension::Fraction(_)), Some(_)) => dimension
            .map_or(current, |d| {
                d.resolve(f64::from(available.unwrap_or(0).max(1))) as f32
            }),
        _ => current,
    };
    [
        axis(properties.width, size[0], bounds.map(|b| b[0])),
        axis(properties.height, size[1], bounds.map(|b| b[1])),
    ]
}

impl Programs {
    pub fn set_opening(&mut self, catalog: Catalog) {
        self.opening.catalog = catalog;
    }

    pub fn opening_selected<H: Host>(&self, stage: &Stage<H>) -> Vec<Probe> {
        stage
            .selected_windows()
            .into_iter()
            .filter_map(|id| {
                let surface = *self.by_stage.get(&id)?;
                let w = self.windows.get(&surface)?;
                let title = self.titles.get(&surface).cloned();
                let name = title
                    .as_deref()
                    .map_or_else(|| format!("Window {id}"), str::to_string);
                let dialog = w.parent.is_some();
                let decision = if dialog {
                    Decision::default()
                } else {
                    self.opening
                        .catalog
                        .decide(w.app_id.as_deref(), title.as_deref())
                };
                Some(Probe {
                    name,
                    app_id: w.app_id.clone().unwrap_or_default(),
                    dialog,
                    decision,
                })
            })
            .collect()
    }

    fn opening_bounds(&self, output: usize) -> Option<[i32; 2]> {
        self.outputs
            .get(output)
            .and_then(|o| self.comp.usable_area(*o))
            .map(|r| [r.w, r.h])
    }

    pub(super) fn opening_decide(
        &mut self,
        surface: SurfaceId,
        app_id: Option<&str>,
        title: Option<&str>,
        size: [f32; 2],
        output: usize,
    ) -> [f32; 2] {
        if self.opening.catalog.rules.is_empty() {
            return size;
        }
        let decision = self.opening.catalog.decide(app_id, title);
        if let Some(why) = &decision.warning {
            eprintln!("lince-interface: opening rules: {why}");
        }
        if decision.matched.is_none() {
            return size;
        }
        let size = sized(&decision.properties, size, self.opening_bounds(output));
        self.opening.pending.insert(surface, decision);
        size
    }

    pub(super) fn opening_take(&mut self, surface: SurfaceId) -> Option<Decision> {
        self.opening.pending.remove(&surface)
    }

    pub(super) fn opening_forget(&mut self, surface: SurfaceId) {
        self.opening.pending.remove(&surface);
    }

    pub(super) fn opening_workspace<H: Host>(
        &self,
        stage: &Stage<H>,
        properties: &Properties,
    ) -> Option<u8> {
        if let Some(ws) = properties
            .workspace
            .and_then(|n| stage.workspace_of_pid(Pid(u128::from(n))))
        {
            return Some(ws);
        }
        let name = properties.output.as_deref()?;
        let output = stage.output_descs().iter().position(|o| o.name == name)?;
        stage.shown_workspace(output)
    }

    pub(super) fn opening_flags<H: Host>(
        &self,
        stage: &mut Stage<H>,
        surface: SurfaceId,
        properties: &Properties,
    ) {
        let Some(w) = self.windows.get(&surface) else {
            return;
        };
        let Some(id) = w.stage else { return };
        if let Some(floating) = properties.floating {
            let known = w.pid.map_or(0, |(_, flags)| flags.0);
            let bits = if floating {
                known | PlacementFlags::FLOATING
            } else {
                known & !PlacementFlags::FLOATING
            };
            if bits != known || w.pid.is_none() {
                stage.set_window_flags(id, PlacementFlags(bits));
            }
        }
        if let Some(maximised) = properties.maximized {
            stage.program_maximise(id, maximised);
        }
    }

    pub fn reapply_opening<H: Host>(&mut self, stage: &mut Stage<H>, command: u32) -> Vec<String> {
        let selected = stage.selected_windows();
        if selected.is_empty() {
            return vec![
                "Select a program window first: its opening rule is applied again.".into(),
            ];
        }
        let bounds = self.opening_bounds(stage.active_output());
        let mut lines = Vec::new();
        for id in selected {
            let Some(&surface) = self.by_stage.get(&id) else {
                continue;
            };
            let Some(w) = self.windows.get(&surface) else {
                continue;
            };
            let title = self.titles.get(&surface).cloned();
            let name = title
                .as_deref()
                .map_or_else(|| format!("Window {id}"), str::to_string);
            if w.parent.is_some() {
                lines.push(format!("{name}: a dialog stays with its parent."));
                continue;
            }
            let decision = self
                .opening
                .catalog
                .decide(w.app_id.as_deref(), title.as_deref());
            let Some(matched) = &decision.matched else {
                lines.push(
                    decision
                        .warning
                        .clone()
                        .unwrap_or_else(|| format!("{name}: no opening rule matches.")),
                );
                continue;
            };
            let properties = &decision.properties;
            let mut done: Vec<&str> = Vec::new();
            if let Some(to) = self.opening_workspace(stage, properties)
                && stage.ask_window_move(command, id, to)
            {
                done.push("workspace");
            }
            let size = sized(properties, w.size, bounds);
            if size != w.size && w.fullscreen.is_none() {
                if let Some(w) = self.windows.get_mut(&surface) {
                    w.size = size;
                    let cfg = super::toplevel_configure(w, bounds);
                    if let Some(c) = self.comp.configure_toplevel(surface, &cfg)
                        && let Some(w) = self.windows.get_mut(&surface)
                    {
                        w.configured = Some(c);
                    }
                }
                done.push("size");
            }
            if properties.floating.is_some() || properties.maximized.is_some() {
                self.opening_flags(stage, surface, properties);
                done.push("state");
            }
            lines.push(match done.is_empty() {
                true => format!(
                    "{name}: rule “{}” (revision {}) changes nothing.",
                    matched.title, matched.revision
                ),
                false => format!(
                    "{name}: rule “{}” (revision {}) applied: {}.",
                    matched.title,
                    matched.revision,
                    done.join(", ")
                ),
            });
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rules_size_is_pixels_or_a_fraction_of_the_usable_area() {
        let p = Properties {
            width: Some(Dimension::Pixels(1200)),
            height: Some(Dimension::Fraction([1, 2])),
            ..Properties::default()
        };
        assert_eq!(
            sized(&p, [800.0, 600.0], Some([1920, 1000])),
            [1200.0, 500.0]
        );
        assert_eq!(sized(&p, [800.0, 600.0], None), [1200.0, 600.0]);
        assert_eq!(
            sized(&Properties::default(), [800.0, 600.0], Some([1920, 1000])),
            [800.0, 600.0]
        );
    }
}
