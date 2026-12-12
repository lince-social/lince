//! Effects shown inside an item (render's DR-94; the old `description/shader*`: the `wgsl`
//! fence's live preview inside a description, its extent, its scheduling under pressure, its
//! snapshots and its volume mode).
//!
//! An embedded preview is an effect view like an item's, with two differences: its image is
//! sized from a box inside the item instead of the item's own, and it is shown through an image
//! slot of Content's — the one `Image` prims in the item's chunks name — instead of a Surface
//! prim of the Stage's. So it scrolls, clips and stacks with the content around it, as a picture
//! or a media stream does (`stage::images`, `stage::media`), and everything else is the effect
//! path as it is:
//!
//! - **its check** on the effects worker, with the findings for Content (`report`);
//! - **its extent**: the image is the box at the view's scale times the resolution step, each
//!   side within the effects' limits (`image_size`), a new ring once a new size is steady;
//! - **its scheduling under pressure**: one slice in flight for all effects, 25 % of the period,
//!   resolution and rate steps down when its images take too long, back up when they keep up;
//!   no demand, no work, while its item's row is not in view;
//! - **a snapshot**: `frozen` draws one image and no more (`Cadence::Frozen`); a program that
//!   never reads its time is drawn once anyway;
//! - **the spatial modes**: a volume is marched (`super::super::volume`, behind its own gate); a
//!   mesh preview on generated geometry, with instances and lighting, is not built.
//!
//! It follows one view: the first that showed its item's workspace when it was asked for. A
//! second output showing the same item shows the same images, drawn for the first one's scale.
//!
//! **Gated** (`lince_wire::unvalidated`, path `embedded-effect`): validate on lavapipe
//! (validation and GPU-assisted validation) before first real-GPU use. With the gate closed a
//! request is counted as ignored and the slot shows nothing (Content asks for none then).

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

/// Cumulative measurements for a single-item preview on an isolated Stage.
/// Sample after the first image and again across the run. The tables cover
/// the whole Stage; primitive bytes cover Content's initial arena block.
/// Arm Content's wake during the interval, as a parked consumer would.
#[derive(Debug, Clone, Copy)]
pub struct EmbeddedCounters {
    pub images: u64,
    /// One push shared by all the tiles of a view in a submitted slice.
    pub time_pushes: u64,
    pub primitive_bytes: u64,
    /// Root, inner and clip records. Excludes the rotating image slot.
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

/// The largest side of a preview's box, logical px: a request with a larger one is brought to it
/// (the image's own limits are the effects', `image_size`).
pub const BOX_MAX: f32 = 4096.0;
/// The most embedded previews at once; one asked for beyond them shows nothing.
pub const MOST: usize = 64;

/// Whether embedded previews run in this process: the gate of unvalidated GPU paths is open.
pub fn embedded_effects() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::EMBEDDED_EFFECT)
}

/// `size` as a preview's box: each side a number within 1 to [`BOX_MAX`]; `None` when a side is
/// not a number or not positive.
pub fn box_of(size: [f32; 2]) -> Option<[f32; 2]> {
    (size[0].is_finite() && size[1].is_finite() && size[0] > 0.0 && size[1] > 0.0)
        .then(|| [size[0].clamp(1.0, BOX_MAX), size[1].clamp(1.0, BOX_MAX)])
}

impl<H: Host> Stage<H> {
    /// `ShellRequest::EffectPreview`: image slot `slot` (one of Content's) shows the images of the
    /// effect `source` from now on, sized for a box of `size` logical px inside `item`; `steps`
    /// 16, 32 or 64 marches it as a volume, 0 is a flat effect; `frozen` draws one image. Asked
    /// again for a slot that shows one, it changes its program, its box and its cadence. Whether
    /// the slot shows an effect after the call.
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

    /// The embedded preview in image slot `slot` ends (`ShellRequest::DropImage`): the slot names
    /// nothing, its ring retires past the frames and the slice that may read it. Whether there
    /// was one. One branch when no effect is shown.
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

    /// The embedded previews shown now: each slot with its item (tests, probes).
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
