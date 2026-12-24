use super::{Cadence, EffectStats, EffectView};
use crate::geom::Rect;
use crate::host::Host;
use crate::scene::alloc::ArenaRange;
use crate::scene::types::SurfaceGpu;
use crate::stage::{Stage, StageStatus};
use crate::time::now_ns;
use lince_wire::{ItemId, slots};
use lince_world::effect::EffectMode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Debug, Clone, Copy)]
pub struct EmbeddedCounters {
    pub images: u64,
    pub time_pushes: u64,
    pub primitive_bytes: u64,
    pub item_table_bytes: u64,
    pub surface_table_bytes: u64,
    pub content_transactions: u64,
    pub content_requests: u64,
    pub content_wakes: u64,
}

impl StageStatus {
    pub fn embedded_counters(
        &self,
        content: &lince_wire::ContentEnds,
        grants: &lince_wire::ContentGrants,
    ) -> EmbeddedCounters {
        EmbeddedCounters {
            images: self.embedded_images.load(Ordering::Acquire),
            time_pushes: self.embedded_time_pushes.load(Ordering::Relaxed),
            primitive_bytes: grants.block.written_bytes(),
            item_table_bytes: self.item_table_bytes.load(Ordering::Relaxed),
            surface_table_bytes: self.surface_table_bytes.load(Ordering::Relaxed),
            content_transactions: self.txns.load(Ordering::Relaxed),
            content_requests: self.content_requests.load(Ordering::Relaxed),
            content_wakes: content.wake.wakes_sent(),
        }
    }
}

pub const BOX_MAX: f32 = 4096.0;
pub const MOST: usize = 64;

pub fn embedded_effects() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::EMBEDDED_EFFECT)
}

pub fn box_of(size: [f32; 2]) -> Option<[f32; 2]> {
    (size[0].is_finite() && size[1].is_finite() && size[0] > 0.0 && size[1] > 0.0)
        .then(|| [size[0].clamp(1.0, BOX_MAX), size[1].clamp(1.0, BOX_MAX)])
}

impl<H: Host> Stage<H> {
    #[allow(
        clippy::too_many_arguments,
        reason = "the slot's item, program, box, cadence and report"
    )]
    pub fn show_embedded_effect(
        &mut self,
        slot: u32,
        item: ItemId,
        source: &str,
        steps: u32,
        size: [f32; 2],
        frozen: bool,
        report: Option<(u64, u64)>,
    ) -> bool {
        let (Some(row), Some(size)) = (self.item_row(item), box_of(size)) else {
            self.counters.requests_ignored += 1;
            return false;
        };
        let volume = steps != 0;
        if !embedded_effects()
            || !(slots::SURFACE..slots::SURFACE_END).contains(&slot)
            || (volume && !super::super::volume::volume_effects())
        {
            self.counters.requests_ignored += 1;
            return false;
        }
        let mode = if volume {
            Some(EffectMode::Volume {
                steps: lince_world::effect::volume::steps_of(steps),
            })
        } else {
            None
        };
        let cadence = if frozen {
            Cadence::Frozen
        } else {
            Cadence::EveryFrame
        };
        let e = &mut self.spatial.effects;
        if let Some(i) = e
            .views
            .iter()
            .position(|v| v.embed.is_some() && v.slot == Some(slot))
        {
            e.next_mode = mode;
            let (program, inputs) = e.program_for(source);
            e.next_mode = None;
            let v = &mut e.views[i];
            v.candidate = if v.program == Some(program) {
                None
            } else {
                Some(program)
            };
            v.take_inputs(inputs);
            v.report = report.or(v.report);
            v.cadence = cadence;
            v.embed = Some(size);
            v.item = item;
            v.row = row;
            e.drop_unused_programs();
            self.effect_programs_landed();
            self.effect_reports(program);
            return true;
        }
        if e.views.iter().filter(|v| v.embed.is_some()).count() >= MOST {
            self.counters.requests_ignored += 1;
            return false;
        }
        let workspace = self
            .shell
            .placements
            .workspace
            .get(row as usize)
            .copied()
            .unwrap_or(0);
        let view = self
            .shell
            .workspaces
            .get(workspace as usize)
            .and_then(|ws| ws.shown_by.first().copied())
            .unwrap_or(0);
        if self.shell.views.get(view as usize).is_none() {
            self.counters.requests_ignored += 1;
            return false;
        }
        let now = now_ns();
        let spatial = self.spatial.view(view).is_some();
        let e = &mut self.spatial.effects;
        e.next_mode = mode;
        let (program, inputs) = e.program_for(source);
        e.next_mode = None;
        let id = e.id();
        e.views.push(EffectView {
            id,
            view,
            item,
            row,
            spatial,
            program: None,
            candidate: Some(program),
            report,
            cadence,
            started: now,
            ring: None,
            next_ring: None,
            ring_wait: None,
            front: None,
            work: None,
            stale: true,
            want: [0; 2],
            want_since: now,
            res_step: 0,
            hz_step: 0,
            rate: None,
            skips: 0,
            good: 0,
            last_start: 0,
            last_image: 0,
            shown: true,
            demand: false,
            area: 0.0,
            slot: Some(slot),
            prims: ArenaRange::EMPTY,
            prim_bounds: Rect::EMPTY,
            stats: Arc::new(EffectStats {
                res_pct: AtomicU32::new(100),
                ..EffectStats::default()
            }),
            material: None,
            slots: None,
            embed: Some(size),
            inputs,
            readback: None,
        });
        self.tables.surfaces.write(slot, SurfaceGpu::default());
        self.effect_programs_landed();
        self.effect_reports(program);
        if let Some(o) = self
            .shell
            .views
            .get(view as usize)
            .map(|v| v.output as usize)
            && let Some(out) = self.outputs.get_mut(o)
        {
            out.damage.add_full();
            out.dirty = true;
        }
        true
    }

    pub(crate) fn hide_embedded_effect(&mut self, slot: u32) -> bool {
        if self.spatial.effects.views.is_empty() {
            return false;
        }
        let Some(i) = self
            .spatial
            .effects
            .views
            .iter()
            .position(|v| v.embed.is_some() && v.slot == Some(slot))
        else {
            return false;
        };
        self.spatial.effects.views[i].slot = None;
        self.tables.surfaces.write(slot, SurfaceGpu::default());
        self.damage_image_slot(slot);
        self.remove_effect_view(i);
        true
    }

    pub fn embedded_effects_shown(&self) -> Vec<(u32, ItemId)> {
        self.spatial
            .effects
            .views
            .iter()
            .filter(|v| v.embed.is_some())
            .filter_map(|v| v.slot.map(|s| (s, v.item)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_previews_box_is_two_positive_numbers_within_the_limit() {
        assert_eq!(box_of([320.0, 180.0]), Some([320.0, 180.0]));
        assert_eq!(box_of([0.25, 1.0e9]), Some([1.0, BOX_MAX]));
        for bad in [
            [0.0, 10.0],
            [10.0, -1.0],
            [f32::NAN, 10.0],
            [10.0, f32::INFINITY],
        ] {
            assert_eq!(box_of(bad), None, "{bad:?}");
        }
    }
}
