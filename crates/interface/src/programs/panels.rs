use super::{Programs, window_tree};
use lince_compositor::{KeyboardInteractivity, Layer, OutputId, Rect, SurfaceId, WindowSurface};
use lince_stage::host::Host;
use lince_stage::input::route::Target;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::Stage;
use lince_wire::screen::layer;
use std::collections::BTreeMap;

pub(super) type Panels = BTreeMap<SurfaceId, Panel>;

#[derive(Debug)]
pub(super) struct Panel {
    output: OutputId,
    rect: Rect,
    layer: u8,
    keyboard: KeyboardInteractivity,
    shown: Option<(u32, u8)>,
    restore: Target,
}

impl Panel {
    fn centre(&self) -> [f64; 2] {
        let r = self.rect;
        [r.x as f64 + r.w as f64 * 0.5, r.y as f64 + r.h as f64 * 0.5]
    }

    fn place<H: Host>(&mut self, stage: &mut Stage<H>, id: u32, workspace: u8) {
        self.shown = Some((id, workspace));
        stage.place_panel(
            id,
            workspace,
            self.centre(),
            self.layer,
            self.keyboard != KeyboardInteractivity::None,
        );
        if self.keyboard == KeyboardInteractivity::Exclusive
            && stage.keyboard_target() != Target::Program(id)
        {
            self.restore = stage.keyboard_target();
            stage.set_focus(Target::Program(id), false);
        }
    }
}

impl Programs {
    pub(super) fn panel_placed<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        surface: SurfaceId,
        output: OutputId,
        kind: Layer,
        rect: Rect,
        keyboard: KeyboardInteractivity,
    ) {
        let layer = match (kind, keyboard) {
            (Layer::Overlay, _) | (Layer::Top, KeyboardInteractivity::Exclusive) => layer::MENU,
            (Layer::Top, _) => layer::PANEL,
            (Layer::Background | Layer::Bottom, _) => return self.panel_destroy(stage, surface),
        };
        self.comp.set_surface_outputs(surface, &[output]);
        let panel = self.panels.entry(surface).or_insert(Panel {
            output,
            rect,
            layer,
            keyboard,
            shown: None,
            restore: Target::None,
        });
        panel.rect = rect;
        panel.output = output;
        panel.layer = layer;
        panel.keyboard = keyboard;
        if let Some((id, ws)) = panel.shown {
            panel.place(stage, id, ws);
        }
    }

    pub(super) fn panel_map<H: Host>(&mut self, stage: &mut Stage<H>, surface: SurfaceId) {
        let Some(panel) = self.panels.get_mut(&surface) else {
            return;
        };
        let Some(ws) = self
            .outputs
            .iter()
            .position(|o| *o == panel.output)
            .and_then(|o| stage.panel_workspace(o))
        else {
            return;
        };
        let entries = self.comp.window_tree(surface);
        if panel.shown.is_some() || entries.is_empty() {
            return;
        }
        let (size, tree) = window_tree(&entries, None);
        let [x, y] = panel.centre();
        if let Some(id) = stage.map_window(ws, Pose::flat(x, y), size, &tree) {
            self.by_stage.insert(id, surface);
            panel.place(stage, id, ws);
        }
    }

    pub(super) fn panels_follow<H: Host>(&mut self, stage: &mut Stage<H>) {
        for panel in self.panels.values_mut() {
            if let Some((id, old)) = panel.shown
                && let Some(index) = self.outputs.iter().position(|o| *o == panel.output)
                && let Some(ws) = stage.panel_workspace(index)
                && ws != old
            {
                panel.place(stage, id, ws);
            }
        }
    }

    pub(super) fn panel_tree<H: Host>(
        &self,
        stage: &mut Stage<H>,
        root: SurfaceId,
        entries: &[WindowSurface],
    ) -> bool {
        let Some(panel) = self.panels.get(&root) else {
            return false;
        };
        if let Some((id, _)) = panel.shown {
            let (size, tree) = window_tree(entries, None);
            stage.set_window_tree(id, size, &tree);
        }
        true
    }

    pub(super) fn panel_unmap<H: Host>(&mut self, stage: &mut Stage<H>, surface: SurfaceId) {
        if let Some(panel) = self.panels.get_mut(&surface)
            && let Some((id, _)) = panel.shown.take()
        {
            self.by_stage.remove(&id);
            stage.remove_panel(id, std::mem::take(&mut panel.restore));
        }
    }

    pub(super) fn panel_destroy<H: Host>(&mut self, stage: &mut Stage<H>, surface: SurfaceId) {
        self.panel_unmap(stage, surface);
        self.panels.remove(&surface);
    }
}
