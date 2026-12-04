//! The plane step (design: `04c` C4 and C7, "direct scan-out and overlay planes are deferred;
//! the plane step in `compose` remains as the hook"; brought forward for the owner's priority:
//! a frame that needs no composition costs no GPU time and no wait).
//!
//! The Stage offers the program buffers that could skip composition: opaque, axis-aligned, with
//! nothing composed above them, in paint order (bottom first). The host decides which ones the
//! hardware takes:
//! - **direct scan-out**: the bottom candidate covers the whole output 1:1 and the primary
//!   plane accepts its format and modifier. The frame then renders nothing; the primary plane
//!   shows the program's own buffer.
//! - **overlay planes**: further candidates go on the CRTC's overlay planes, in zpos order,
//!   where a plane accepts the format and modifier. A frame that composes the rest carries them
//!   too.
//!
//! An opaque candidate is shown with its alpha ignored (the plane's `pixel blend mode` "None",
//! H-25): a format with alpha (ARGB, as most Vulkan and EGL programs' buffers are, with an opaque
//! region) goes on a plane only where the plane can ignore it, and shows as its opaque region
//! says whatever its alpha channel holds. A translucent candidate is blended pre-multiplied.
//!
//! Each plan's shape (formats, modifiers, sizes, planes) is checked once with a `TEST_ONLY`
//! commit and cached; frames with the same shape go straight out. A program buffer's
//! framebuffer is made once (PRIME import + `ADDFB2`) and cached by the Stage's buffer id. A
//! buffer that leaves the planes is released when the commit that replaced it flips
//! ([`DrmHost::take_released`]); a buffer the program destroyed loses its framebuffer then.
//!
//! The program's buffer is complete when the Stage offers it (the Stage latches only buffers
//! whose readiness fence has signalled, C7 K2), so these commits carry no fence.

use super::slot::{OverlayUse, Pending, SlotState};
use super::{DrmHost, is_busy};
use crate::kms::commit::{AtomicRequest, CommitFlags, PlaneProps};
use crate::kms::device::import_dmabuf_fb;
use crate::kms::formats::{MOD_INVALID, has_alpha};
use crate::kms::model::PlaneKind;
use lince_stage::host::{CursorUpdate, OutputId};
use lince_stage::surfaces::DmabufDesc;

/// A program buffer the Stage would rather put on a plane than compose.
#[derive(Debug)]
pub struct PlaneCandidate<'a> {
    /// The Stage's id of the buffer, stable while the program keeps it.
    pub buffer: u64,
    pub dmabuf: &'a DmabufDesc,
    /// The part of the buffer shown, buffer px: x, y, w, h.
    pub src: [u32; 4],
    /// Where it lands, output device px: x, y, w, h.
    pub dst: [i32; 4],
    /// Opaque wherever it is shown.
    pub opaque: bool,
}

/// Which candidates the hardware takes this frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanePlan {
    /// The primary plane shows this buffer: compose nothing and call
    /// [`DrmHost::present_direct`].
    pub direct: Option<u64>,
    /// (buffer, plane) on overlay planes; the next commit of the output carries them.
    pub overlays: Vec<(u64, u32)>,
}

/// A program buffer's framebuffer on the KMS device.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ClientFb {
    pub fb: u32,
    pub fourcc: u32,
    pub modifier: u64,
    /// The Stage destroyed the buffer: the framebuffer goes once no plane shows it.
    pub forgotten: bool,
}

impl DrmHost {
    /// The framebuffer of a program buffer, made on first use.
    fn client_fb(&mut self, c: &PlaneCandidate<'_>) -> Option<ClientFb> {
        if let Some(f) = self.client_fbs.get(&c.buffer) {
            return Some(*f);
        }
        let fb = import_dmabuf_fb(self.dev.as_ref(), c.dmabuf).ok()?;
        let f = ClientFb {
            fb,
            fourcc: c.dmabuf.fourcc,
            modifier: c.dmabuf.modifier,
            forgotten: false,
        };
        self.client_fbs.insert(c.buffer, f);
        Some(f)
    }

    /// The property ids of a plane, resolved once.
    fn plane_props(&mut self, plane: u32) -> Option<PlaneProps> {
        if let Some(p) = self.plane_props.get(&plane) {
            return Some(p.clone());
        }
        let p = PlaneProps::resolve(self.snapshot.plane(plane)?).ok()?;
        self.plane_props.insert(plane, p.clone());
        Some(p)
    }

    /// Whether `plane` takes `fourcc` with `modifier`.
    fn plane_takes(&self, plane: u32, fourcc: u32, modifier: u64) -> bool {
        self.snapshot.plane(plane).is_some_and(|p| {
            let mods = p.modifiers_for(fourcc);
            mods.contains(&modifier) || (modifier == MOD_INVALID && !mods.is_empty())
        })
    }

    /// The overlay planes of output `o`'s CRTC, lowest zpos first.
    fn overlay_planes(&self, o: OutputId) -> Vec<u32> {
        let Some(slot) = self.slots.get(o) else {
            return Vec::new();
        };
        let mut v: Vec<(u64, u32)> = self
            .snapshot
            .planes
            .iter()
            .filter(|p| p.kind == PlaneKind::Overlay && p.can_drive(slot.asg.crtc_index))
            .map(|p| (p.props.value("zpos").unwrap_or(u64::from(p.id)), p.id))
            .collect();
        v.sort_unstable();
        v.into_iter().map(|(_, id)| id).collect()
    }

    /// Adds the overlay planes of `next` to `req`, and turns off the ones `committed` used that
    /// `next` does not.
    pub(crate) fn overlay_entries(
        &mut self,
        o: OutputId,
        next: &[OverlayUse],
        req: &mut AtomicRequest,
    ) {
        let crtc = self.slots[o].asg.crtc;
        let committed = self.slots[o].planes.committed_overlays.clone();
        for u in next {
            if let Some(pp) = self.plane_props(u.plane) {
                req.plane_rect(&pp, crtc, u.fb, u.src, u.dst);
                req.plane_blend(&pp, u.opaque);
            }
        }
        for u in committed
            .iter()
            .filter(|u| !next.iter().any(|n| n.plane == u.plane))
        {
            if let Some(pp) = self.plane_props(u.plane) {
                req.plane_off(pp.id, pp.fb_id, pp.crtc_id);
            }
        }
    }

    /// A commit of output `o` carrying `direct` on the primary plane and the planned overlays
    /// succeeded: what it stops showing is released at its flip.
    pub(crate) fn planes_committed(&mut self, o: OutputId, direct: Option<u64>) {
        let p = &mut self.slots[o].planes;
        let mut gone: Vec<u64> = p
            .committed_overlays
            .iter()
            .map(|u| u.buffer)
            .filter(|b| !p.next_overlays.iter().any(|n| n.buffer == *b) && Some(*b) != direct)
            .collect();
        if let Some(old) = p.committed_direct
            && Some(old) != direct
            && !p.next_overlays.iter().any(|n| n.buffer == old)
        {
            gone.push(old);
        }
        p.release_on_flip.extend(gone);
        p.committed_direct = direct;
        p.committed_overlays = p.next_overlays.clone();
        if !p.committed_overlays.is_empty() {
            self.slots[o].stats.overlay_frames += 1;
        }
    }

    /// The commit of output `o` flipped: buffers it stopped showing are released; framebuffers
    /// of destroyed buffers go.
    pub(crate) fn planes_flipped(&mut self, o: OutputId) {
        let gone = std::mem::take(&mut self.slots[o].planes.release_on_flip);
        for b in gone {
            if self.client_fbs.get(&b).is_some_and(|f| f.forgotten)
                && let Some(f) = self.client_fbs.remove(&b)
            {
                self.dev.remove_fb(f.fb);
            }
            self.slots[o].planes.released.push(b);
        }
    }

    /// Everything on output `o`'s planes is gone (pause, mode set): released at once.
    pub(crate) fn planes_lost(&mut self, o: OutputId) {
        let p = &mut self.slots[o].planes;
        let mut gone: Vec<u64> = p.committed_overlays.drain(..).map(|u| u.buffer).collect();
        gone.extend(p.committed_direct.take());
        gone.append(&mut p.release_on_flip);
        p.next_direct = None;
        p.next_overlays.clear();
        p.release_on_flip = gone;
        self.planes_flipped(o);
    }

    /// The plane step for output `o`'s next frame (see the module). Returns what the hardware
    /// takes; the plan holds until the next call. An empty `candidates` clears it.
    pub fn plan_planes(&mut self, o: OutputId, candidates: &[PlaneCandidate<'_>]) -> PlanePlan {
        let mut plan = PlanePlan::default();
        let Some(slot) = self.slots.get_mut(o) else {
            return plan;
        };
        slot.planes.next_direct = None;
        slot.planes.next_overlays.clear();
        if !self.active || slot.state != SlotState::Active || candidates.is_empty() {
            return plan;
        }
        let (w, h) = slot.size();
        let primary = slot.asg.primary;
        let props = slot.props.clone();
        let crtc = slot.asg.crtc;
        let ring_fb = slot
            .front
            .and_then(|f| slot.ring.get(f))
            .or(slot.ring.first())
            .map(|b| b.buf.fb);

        let mut rest = candidates;
        let mut direct_fb = None;
        let c = &candidates[0];
        let covers = c.dst == [0, 0, w as i32, h as i32]
            && c.src == [0, 0, w, h]
            && c.dmabuf.width == w
            && c.dmabuf.height == h;
        let shows_opaque = !has_alpha(c.dmabuf.fourcc) || props.primary.ignores_alpha();
        if covers
            && c.opaque
            && shows_opaque
            && self.plane_takes(primary, c.dmabuf.fourcc, c.dmabuf.modifier)
            && let Some(f) = self.client_fb(c)
        {
            let key = vec![
                o as u64,
                1,
                u64::from(f.fourcc),
                f.modifier,
                u64::from(w),
                u64::from(h),
                u64::from(c.dmabuf.planes.first().map_or(0, |p| p.stride)),
            ];
            let ok = self.test_cached(key, |req| {
                req.flip(&props, f.fb, None, None);
                req.plane_blend(&props.primary, true);
            });
            if ok {
                plan.direct = Some(c.buffer);
                direct_fb = Some(f.fb);
                rest = &candidates[1..];
            }
        }

        let planes = self.overlay_planes(o);
        let ignores_alpha: Vec<bool> = planes
            .iter()
            .map(|&p| self.plane_props(p).is_some_and(|pp| pp.ignores_alpha()))
            .collect();
        let mut uses: Vec<OverlayUse> = Vec::new();
        let mut next_plane = 0usize;
        for c in rest {
            let needs_none = c.opaque && has_alpha(c.dmabuf.fourcc);
            let Some(k) = (next_plane..planes.len()).find(|&k| {
                (!needs_none || ignores_alpha[k])
                    && self.plane_takes(planes[k], c.dmabuf.fourcc, c.dmabuf.modifier)
            }) else {
                continue;
            };
            let Some(f) = self.client_fb(c) else {
                continue;
            };
            next_plane = k + 1;
            uses.push(OverlayUse {
                plane: planes[k],
                buffer: c.buffer,
                fb: f.fb,
                src: c.src,
                dst: c.dst,
                opaque: c.opaque,
            });
        }
        while !uses.is_empty() {
            let mut key = vec![o as u64, 2, u64::from(direct_fb.is_some())];
            for u in &uses {
                let f = self.client_fbs.values().find(|f| f.fb == u.fb).copied();
                key.extend([
                    u64::from(u.plane),
                    f.map_or(0, |f| u64::from(f.fourcc)),
                    f.map_or(0, |f| f.modifier),
                    u64::from(u.src[2]),
                    u64::from(u.src[3]),
                    u.dst[2] as u64,
                    u.dst[3] as u64,
                    u64::from(u.opaque),
                ]);
            }
            let test_uses = uses.clone();
            let props_c = props.clone();
            let mut overlay_props = Vec::new();
            for u in &test_uses {
                overlay_props.push(self.plane_props(u.plane));
            }
            let primary_fb = direct_fb.or(ring_fb);
            let ok = self.test_cached(key, |req| {
                if let Some(fb) = primary_fb {
                    req.flip(&props_c, fb, None, None);
                }
                for (u, pp) in test_uses.iter().zip(&overlay_props) {
                    if let Some(pp) = pp {
                        req.plane_rect(pp, crtc, u.fb, u.src, u.dst);
                        req.plane_blend(pp, u.opaque);
                    }
                }
            });
            if ok {
                break;
            }
            uses.pop();
        }
        plan.overlays = uses.iter().map(|u| (u.buffer, u.plane)).collect();
        let slot = &mut self.slots[o];
        slot.planes.next_direct = plan.direct;
        slot.planes.next_overlays = uses;
        plan
    }

    /// A `TEST_ONLY` commit of what `build` writes, cached by `key` (a plan's shape).
    fn test_cached(&mut self, key: Vec<u64>, build: impl FnOnce(&mut AtomicRequest)) -> bool {
        if let Some(&ok) = self.plane_tests.get(&key) {
            return ok;
        }
        let mut req = AtomicRequest::new();
        build(&mut req);
        let ok = self
            .dev
            .commit(
                &req,
                CommitFlags {
                    test_only: true,
                    ..CommitFlags::default()
                },
            )
            .is_ok();
        if let Some(o) = key.first().map(|&o| o as usize)
            && let Some(s) = self.slots.get_mut(o)
        {
            s.stats.plane_tests += 1;
        }
        self.plane_tests.insert(key, ok);
        ok
    }

    /// Frame `serial` of output `o` as planned with a direct buffer: the primary plane shows the
    /// program's buffer, with the planned overlays and the cursor; nothing was composed. `false`
    /// when there is no direct plan or the CRTC is busy: the Stage then composes the frame
    /// instead.
    pub fn present_direct(&mut self, o: OutputId, serial: u64, cursor: CursorUpdate) -> bool {
        let Some(buffer) = self.slots.get(o).and_then(|s| s.planes.next_direct) else {
            return false;
        };
        let Some(f) = self.client_fbs.get(&buffer).copied() else {
            return false;
        };
        if !self.active
            || self.slots[o].state != SlotState::Active
            || !self.slots[o].crtc_free()
            || self.slots[o].waiting.is_some()
        {
            return false;
        }
        self.apply_cursor(o, &cursor);
        let mut req = AtomicRequest::new();
        req.flip(&self.slots[o].props, f.fb, None, None);
        req.plane_blend(&self.slots[o].props.primary, true);
        let next = self.slots[o].planes.next_overlays.clone();
        self.overlay_entries(o, &next, &mut req);
        let carries_cursor = self.slots[o].cursor.dirty();
        if carries_cursor {
            let c = self.slots[o].cursor.plane();
            req.cursor(&self.slots[o].props, c);
        }
        let p = &self.slots[o].planes;
        let tearing = p.next_tearing
            && !p.async_refused
            && self.snapshot.caps.atomic_async_page_flip
            && !carries_cursor
            && next.is_empty()
            && p.committed_direct.is_some();
        let mut result = self.dev.commit(
            &req,
            if tearing {
                CommitFlags::FLIP_ASYNC
            } else {
                CommitFlags::FLIP
            },
        );
        if tearing && result.as_ref().is_err_and(|e| !is_busy(e)) {
            self.slots[o].planes.async_refused = true;
            result = self.dev.commit(&req, CommitFlags::FLIP);
        }
        match result {
            Ok(()) => {
                let slot = &mut self.slots[o];
                slot.frame_no += 1;
                slot.pending = Some(Pending::Direct { serial, buffer });
                slot.stats.frames += 1;
                slot.stats.direct_frames += 1;
                if carries_cursor {
                    let freed = slot.cursor.committed_now();
                    slot.cursor_due = None;
                    super::free_cursor_images(self.dev.as_ref(), freed);
                }
                self.planes_committed(o, Some(buffer));
                true
            }
            Err(e) if is_busy(&e) => false,
            Err(e) => {
                if self.stats.commit_errors < 8 {
                    eprintln!(
                        "lince-host-drm: {}: direct scan-out commit failed: {e}",
                        self.slots[o].name
                    );
                }
                self.stats.commit_errors += 1;
                self.plane_tests
                    .retain(|k, _| k.first() != Some(&(o as u64)));
                self.slots[o].planes.next_direct = None;
                false
            }
        }
    }

    /// Frame `serial` of output `o` that changes only what its overlay planes show (P-11): the
    /// planned overlays and the cursor are committed with the primary plane left as it is, so a
    /// video frame on an overlay needs no composition. `false` without a plan of overlays alone,
    /// before the primary plane shows anything, or with the CRTC busy: the Stage then composes.
    pub fn present_overlays(&mut self, o: OutputId, serial: u64, cursor: CursorUpdate) -> bool {
        let Some(slot) = self.slots.get(o) else {
            return false;
        };
        let p = &slot.planes;
        if p.next_overlays.is_empty()
            || p.next_direct.is_some()
            || (slot.front.is_none() && p.committed_direct.is_none())
        {
            return false;
        }
        if !self.active
            || slot.state != SlotState::Active
            || !slot.crtc_free()
            || slot.waiting.is_some()
        {
            return false;
        }
        self.apply_cursor(o, &cursor);
        let mut req = AtomicRequest::new();
        let next = self.slots[o].planes.next_overlays.clone();
        self.overlay_entries(o, &next, &mut req);
        let carries_cursor = self.slots[o].cursor.dirty();
        if carries_cursor {
            let c = self.slots[o].cursor.plane();
            req.cursor(&self.slots[o].props, c);
        }
        match self.dev.commit(&req, CommitFlags::FLIP) {
            Ok(()) => {
                let slot = &mut self.slots[o];
                slot.pending = Some(Pending::Overlays { serial });
                slot.stats.frames += 1;
                slot.stats.overlay_only_frames += 1;
                if carries_cursor {
                    let freed = slot.cursor.committed_now();
                    slot.cursor_due = None;
                    super::free_cursor_images(self.dev.as_ref(), freed);
                }
                let direct = self.slots[o].planes.committed_direct;
                self.planes_committed(o, direct);
                true
            }
            Err(e) if is_busy(&e) => false,
            Err(e) => {
                if self.stats.commit_errors < 8 {
                    eprintln!(
                        "lince-host-drm: {}: overlay commit failed: {e}",
                        self.slots[o].name
                    );
                }
                self.stats.commit_errors += 1;
                self.plane_tests
                    .retain(|k, _| k.first() != Some(&(o as u64)));
                self.slots[o].planes.next_overlays.clear();
                false
            }
        }
    }

    /// Buffers no plane of output `o` shows any more, since the last call: the Stage may give
    /// them back to their programs.
    pub fn take_released(&mut self, o: OutputId) -> Vec<u64> {
        self.slots
            .get_mut(o)
            .map(|s| std::mem::take(&mut s.planes.released))
            .unwrap_or_default()
    }

    /// The program destroyed a buffer: its framebuffer goes now, or once no plane shows it.
    pub fn forget_buffer(&mut self, buffer: u64) {
        let shown = self.slots.iter().any(|s| {
            let p = &s.planes;
            p.committed_direct == Some(buffer)
                || p.committed_overlays.iter().any(|u| u.buffer == buffer)
                || p.release_on_flip.contains(&buffer)
                || p.next_direct == Some(buffer)
                || p.next_overlays.iter().any(|u| u.buffer == buffer)
        });
        if shown {
            if let Some(f) = self.client_fbs.get_mut(&buffer) {
                f.forgotten = true;
            }
        } else if let Some(f) = self.client_fbs.remove(&buffer) {
            self.dev.remove_fb(f.fb);
        }
    }
}
