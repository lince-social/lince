//! Probe for the H2 fixture's single, stationary table. Count the intersection
//! of actual object copies with the table, never dirty rows or attempted copies.
use super::WorldScene;
use lince_world::instances::TableId;
use std::ops::Range;

pub(crate) struct Population {
    table: TableId,
    rows: Range<u32>,
    pending: Vec<Range<u32>>,
    uploaded: Vec<bool>,
    pending_draw: Option<(u32, u32)>,
    visible: u32,
    drawn: u32,
    peak_dropped: u32,
    settled_frames: u64,
    uploaded_rows: usize,
}

impl WorldScene {
    pub(crate) fn observe_population(&mut self, table: TableId) {
        let Some(rows) = self.world.instances().rows_of(table) else {
            return;
        };
        self.population = Some(Box::new(Population {
            table,
            uploaded: vec![false; rows.len()],
            rows,
            pending: Vec::new(),
            pending_draw: None,
            visible: 0,
            drawn: 0,
            peak_dropped: 0,
            settled_frames: 0,
            uploaded_rows: 0,
        }));
    }

    pub(crate) fn population_report(&self) -> Option<serde_json::Value> {
        let p = self.population.as_ref()?;
        let live = self.world.instances().rows_of(p.table);
        let retained = live.as_ref().map_or(0, |r| r.len());
        Some(serde_json::json!({
            "retained_rows": retained,
            "stable_row_range": live.as_ref() == Some(&p.rows),
            "submitted_unique_rows": p.uploaded_rows,
            "instance_list_capacity": lince_world::gpu::INSTANCE_LIST_CAPACITY,
            "settled_frames": p.settled_frames,
            "last_visible": p.visible,
            "last_culled": retained.saturating_sub(p.visible as usize),
            "last_drawn": p.drawn,
            "max_visible_dropped_after_settling": p.peak_dropped,
        }))
    }
}

impl Population {
    pub(super) fn copy(&mut self, r: Range<u32>) {
        let clipped = r.start.max(self.rows.start)..r.end.min(self.rows.end);
        if !clipped.is_empty() {
            self.pending.push(clipped);
        }
    }

    pub(super) fn draw(&mut self, visible: u32, drawn: u32) {
        self.pending_draw = Some((visible, drawn));
    }

    pub(crate) fn finish(&mut self, submitted: bool) {
        let draw = self.pending_draw.take();
        if !submitted {
            self.pending.clear();
            return;
        }
        for r in self.pending.drain(..) {
            for index in r {
                let flag = &mut self.uploaded[(index - self.rows.start) as usize];
                if !*flag {
                    self.uploaded_rows += 1;
                    *flag = true;
                }
            }
        }
        if let Some((visible, drawn)) = draw
            && self.uploaded_rows == self.rows.len()
        {
            self.visible = visible;
            self.drawn = drawn;
            self.peak_dropped = self.peak_dropped.max(visible.saturating_sub(drawn));
            self.settled_frames += 1;
        }
    }
}
