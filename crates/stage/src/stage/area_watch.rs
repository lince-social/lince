use super::Stage;
use crate::host::Host;
use crate::scene::overlay::{self, Segment};
use crate::shell::placements::{NO_ROW, Row};
use lince_wire::{AreaId, DynCmd, ItemId};

pub const ARROW_PX: f64 = 40.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct AreaWatch {
    pub watched: Option<(ItemId, AreaId, u8)>,
    pub colour: u32,
    pub width: f32,
}

impl Default for AreaWatch {
    fn default() -> Self {
        AreaWatch {
            watched: None,
            colour: crate::shell::select::OUTLINE_COLOUR,
            width: 0.0,
        }
    }
}

impl<H: Host> Stage<H> {
    pub(crate) fn area_watch_follow(&mut self) {
        let want = if self.screen.edit && super::overlay::enabled() {
            self.selection().into_iter().find_map(|item| {
                let area = self.cards.drawn_area_of(item)?;
                let row = self.item_row(item)?;
                Some((
                    item,
                    area,
                    *self.shell.placements.workspace.get(row as usize)?,
                ))
            })
        } else {
            None
        };
        let had = self.cards.watch.watched;
        if had.map(|w| (w.0, w.1)) == want.map(|w| (w.0, w.1)) {
            return;
        }
        self.cards.watch.watched = want;
        self.links.dyn_cmd.send(DynCmd::Watch {
            area: want.map(|w| w.1),
        });
        if let Some((_, _, ws)) = had {
            self.area_watch_set(ws, &[]);
        }
    }

    pub(crate) fn area_watch_snapshot(&mut self, forces: &[(Row, [f32; 2])]) {
        let Some((_, _, ws)) = self.cards.watch.watched else {
            return;
        };
        self.area_watch_set(ws, forces);
    }

    fn area_watch_set(&mut self, ws: u8, forces: &[(Row, [f32; 2])]) {
        let wsi = usize::from(ws);
        let Some(w) = self.shell.workspaces.get_mut(wsi) else {
            return;
        };
        if w.overlay.forces == forces {
            return;
        }
        w.overlay.forces.clear();
        w.overlay.forces.extend_from_slice(forces);
        w.overlay.dirty = true;
        for k in 0..self.shell.workspaces[wsi].shown_by.len() {
            let v = self.shell.workspaces[wsi].shown_by[k] as usize;
            let o = self.shell.views[v].output as usize;
            if let Some(out) = self.outputs.get_mut(o) {
                out.dirty = true;
            }
        }
    }

    pub(super) fn area_watch_lines(&mut self, wsi: usize, out: &mut Vec<Segment>) {
        let Some(ws) = self.shell.workspaces.get(wsi) else {
            return;
        };
        if ws.overlay.forces.is_empty() {
            return;
        }
        let Some(view) = ws
            .shown_by
            .first()
            .and_then(|&v| self.shell.views.get(v as usize))
        else {
            return;
        };
        let length = ARROW_PX / view.camera.zoom.max(1e-9);
        let width = (overlay::FORCE_PX / view.camera.zoom.max(1e-9)) as f32;
        if width != self.cards.watch.width
            && self
                .styles
                .write(overlay::FORCE_STYLE.0, &overlay::force_style(width))
                .is_ok()
        {
            self.cards.watch.width = width;
        }
        let pl = &self.shell.placements;
        let colour = self.cards.watch.colour;
        for &(row, f) in &ws.overlay.forces {
            let i = row as usize;
            if row == NO_ROW
                || i >= pl.resolved.len()
                || pl.workspace.get(i).copied() != Some(wsi as u8)
                || pl.hidden(row)
            {
                continue;
            }
            let n = f64::from(f[0]).hypot(f64::from(f[1]));
            if !(n.is_finite() && n > 0.0) || out.len() >= crate::scene::overlay::MAX_SEGMENTS {
                continue;
            }
            let p = pl.resolved[i].pos;
            let a = [p[0], p[1]];
            let b = [
                a[0] + f64::from(f[0]) / n * length,
                a[1] + f64::from(f[1]) / n * length,
            ];
            out.push(Segment {
                a,
                b,
                colour,
                arrow: true,
                force: true,
            });
        }
    }
}
