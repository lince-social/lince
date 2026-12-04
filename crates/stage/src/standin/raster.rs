//! Stand-in for a visible-lane worker: glyph raster jobs (design: `04c` C6.5).
//!
//! Blocks on its queue; rasters each request with [`crate::text::raster::Rasterizer`]; answers
//! through a ring that wakes the Stage. A request for set `u32::MAX` ends the thread.

use crate::sync::{Receiver, Sender, ThreadStats, Wake};
use crate::text::font::FontDb;
use crate::text::raster::{RasterDone, RasterRequest, Rasterizer};
use std::sync::Arc;

/// The worker's ends of its rings.
#[derive(Debug)]
pub struct RasterLinks {
    pub wake: Arc<Wake>,
    pub rx: Receiver<RasterRequest>,
    pub tx: Sender<RasterDone>,
}

/// What the thread returns when it stops.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct RasterReport {
    pub jobs: u64,
    pub glyphs: u64,
    pub bytes: u64,
    #[cfg(feature = "measure")]
    pub busy_ns: u64,
}

/// Runs the worker until the stop request arrives.
pub fn run(fonts: Arc<FontDb>, mut links: RasterLinks, stats: Arc<ThreadStats>) -> RasterReport {
    stats.register();
    let mut rasterizer = Rasterizer::new();
    let mut report = RasterReport::default();
    loop {
        links.wake.arm();
        if links.rx.is_empty() {
            std::thread::park();
            stats.woke();
        }
        links.wake.disarm();
        links.tx.flush();
        while let Some(req) = links.rx.recv() {
            if req.set == u32::MAX {
                return report;
            }
            let done = rasterizer.raster(&fonts, &req);
            report.jobs += 1;
            report.glyphs += req.glyphs.len() as u64;
            report.bytes += done.data.len() as u64;
            #[cfg(feature = "measure")]
            {
                report.busy_ns += done.worker_ns;
            }
            links.tx.send(done);
            stats.worked();
        }
    }
}
