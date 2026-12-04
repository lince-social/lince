//! The "Rendering" diagnostics of the edit panel's Park tab (the old
//! `topology/surface_budget/ui.rs`): what the interface holds of GPU memory, by what it is for —
//! the offscreen textures (capture targets, pictures, window copies, the glyph atlas, the 3D
//! world), the frames' own images and buffers, and the programs' buffers it imported.
//!
//! The numbers are the Stage's memory ledger (`lince_stage::gpu::ledger`, render's DR-66): counted
//! where memory is allocated and freed, process-wide atomics any thread may read. Nothing is
//! asked of the Stage thread and nothing is polled: the readout is worked out when the page is
//! built and when its "Refresh" is pressed.
//!
//! The page is hosted by the edit panel through `lince_component_hosts::RenderingPage`.
//!
//! Not here, of the old readout: the capture targets' byte budget and "reduced targets" (the new
//! core sizes a capture to its window, with no budget that shrinks it), and the device's extent
//! limit (the Stage reads it at start and nothing refuses a size at run time).

use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_stage::gpu::ledger::{self, Owner, OwnerUse};
use std::rc::Rc;
use std::sync::Arc;

/// Before the Stage's device has allocated anything.
pub const PREPARING: &str = "Preparing rendering diagnostics…";

/// Installs the page's builder for the edit panel's Park tab.
pub fn install(w: &mut World) {
    w.set_ext(Rc::new(lince_component_hosts::RenderingPage(Rc::new(page))));
}

fn now() -> Arc<str> {
    Arc::from(readout(&ledger::snapshot()).as_str())
}

/// The page: its heading, the readout and "Refresh".
fn page(w: &mut World, parent: NodeIdx) {
    look::heading(w, parent, "Rendering");
    let shown = w.signal(now());
    look::status(w, parent, "Rendering diagnostics", move |w| w.get(shown));
    look::button(w, parent, "Refresh rendering diagnostics", move |w| {
        w.set(shown, now())
    });
}

/// What `uses` (the ledger's owners) hold, in words.
pub fn readout(uses: &[OwnerUse]) -> String {
    if uses.is_empty() {
        return PREPARING.into();
    }
    let of = |owners: &[Owner]| -> (u64, u64, u64) {
        uses.iter()
            .filter(|u| owners.contains(&u.owner))
            .fold((0u64, 0u64, 0u64), |a, u| {
                (
                    a.0.saturating_add(u.bytes),
                    a.1.saturating_add(u.count),
                    a.2.saturating_add(u.peak_bytes),
                )
            })
    };
    let mib = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
    let total = ledger::stage_device_bytes(uses);
    let (capture, capture_n, capture_peak) = of(&[Owner::Capture]);
    let (pictures, pictures_n, _) = of(&[Owner::Pictures, Owner::PictureUploads]);
    let (windows, windows_n, _) = of(&[Owner::WindowCopies, Owner::WindowUploads]);
    let (atlas, _, _) = of(&[Owner::Atlas]);
    let (world, _, _) = of(&[Owner::World]);
    let (frames, _, _) = of(&[Owner::Staging, Owner::Targets, Owner::Scanout]);
    let (tables, _, _) = of(&[
        Owner::Arena,
        Owner::AppendTables,
        Owner::Tables,
        Owner::Other,
    ]);
    let (free, _, _) = of(&[
        Owner::BlockFree,
        Owner::BlockFreeImages,
        Owner::BlockFreeUploads,
    ]);
    let (imported, imported_n, _) = of(&[Owner::Imported]);
    format!(
        "GPU memory held by the interface: {:.1} MiB.\n\
         Offscreen textures: capture targets {:.1} MiB in {} (peak {:.1} MiB) · pictures {:.1} MiB in {} · window copies {:.1} MiB in {} · glyph atlas {:.1} MiB · 3D world {:.1} MiB.\n\
         Frames (staging, output and scan-out images): {:.1} MiB · prims and tables: {:.1} MiB · free space kept in shared blocks: {:.1} MiB.\n\
         Buffers imported from programs: {:.1} MiB in {} (the programs' own memory, counted to this device too).\n\
         These figures cover what the interface allocated itself; the driver's own pools and the 3D world's layer images are separate.",
        mib(total),
        mib(capture),
        capture_n,
        mib(capture_peak),
        mib(pictures),
        pictures_n,
        mib(windows),
        windows_n,
        mib(atlas),
        mib(world),
        mib(frames),
        mib(tables),
        mib(free),
        mib(imported),
        imported_n,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(owner: Owner, mib: u64, count: u64, peak_mib: u64) -> OwnerUse {
        OwnerUse {
            owner,
            bytes: mib * 1024 * 1024,
            count,
            peak_bytes: peak_mib * 1024 * 1024,
            allocations: count,
        }
    }

    #[test]
    fn the_readout_names_each_kind_of_memory_and_says_when_nothing_is_counted_yet() {
        assert_eq!(readout(&[]), PREPARING);
        let text = readout(&[
            held(Owner::Capture, 2, 3, 4),
            held(Owner::Pictures, 8, 5, 8),
            held(Owner::PictureUploads, 1, 1, 1),
            held(Owner::Atlas, 16, 1, 16),
            held(Owner::Imported, 32, 2, 32),
        ]);
        assert!(
            text.contains("capture targets 2.0 MiB in 3 (peak 4.0 MiB)"),
            "{text}"
        );
        assert!(text.contains("pictures 9.0 MiB in 6"), "{text}");
        assert!(text.contains("glyph atlas 16.0 MiB"), "{text}");
        assert!(
            text.contains("Buffers imported from programs: 32.0 MiB in 2"),
            "{text}"
        );
        assert!(text.contains("window copies 0.0 MiB in 0"), "{text}");
    }
}
