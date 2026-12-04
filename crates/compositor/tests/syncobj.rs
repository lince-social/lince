//! Explicit synchronization (`linux-drm-syncobj-v1`): a commit's acquire and release points
//! reach the Stage as plain timeline fds; a synchronised subsurface's replaced cached commit
//! hands its release point over; the protocol's errors are raised. Real syncobjs come from the
//! render node; memfds stand in for GPU buffers (the compositor never touches the pixels).

mod common;

use std::collections::BTreeMap;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};

use common::*;
use drm::control::Device as _;
use lince_compositor::*;
use wayland_client::protocol::{wl_buffer, wl_surface};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1;

const AR24: u32 = u32::from_le_bytes(*b"AR24");
const LINEAR: u64 = 0;

struct RenderNode(std::fs::File);
impl AsFd for RenderNode {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
impl drm::Device for RenderNode {}
impl drm::control::Device for RenderNode {}

/// A fresh DRM syncobj timeline as a file descriptor, or `None` without a render node.
fn timeline_fd() -> Option<OwnedFd> {
    let node = RenderNode(
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/dri/renderD128")
            .ok()?,
    );
    let handle = node.create_syncobj(false).ok()?;
    let fd = node.syncobj_to_fd(handle, false).ok()?;
    let _ = node.destroy_syncobj(handle);
    Some(fd)
}

fn config() -> Config {
    let mut formats = BTreeMap::new();
    formats.insert(AR24, vec![LINEAR]);
    Config {
        dmabuf: Some(DmabufConfig::new((226 << 8) | 128, formats)),
        explicit_sync: true,
        ..Config::default()
    }
}

fn dmabuf_buffer(c: &Client, w: i32, h: i32) -> wl_buffer::WlBuffer {
    let fd =
        rustix::fs::memfd_create("fake-dmabuf", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
    rustix::fs::ftruncate(&fd, (w * h * 4) as u64).expect("ftruncate");
    let params = c
        .state
        .g
        .dmabuf
        .as_ref()
        .expect("dmabuf")
        .create_params(&c.qh, ());
    params.add(
        fd.as_fd(),
        0,
        0,
        (w * 4) as u32,
        (LINEAR >> 32) as u32,
        LINEAR as u32,
    );
    params.create_immed(
        w,
        h,
        AR24,
        zwp_linux_buffer_params_v1::Flags::empty(),
        &c.qh,
        BufTag(7),
    )
}

/// A mapped toplevel, its first buffer already shown without explicit sync.
fn window(h: &mut Harness, c: &mut Client) -> (wl_surface::WlSurface, SurfaceId) {
    let (surface, xdg, tl) = c.toplevel();
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h
        .comp
        .configure_toplevel(id, &ToplevelConfigure::default())
        .expect("configure");
    h.deliver(&mut [&mut *c]);
    xdg.ack_configure(serial.0);
    std::mem::forget((xdg, tl));
    (surface, id)
}

fn commit_of(events: &[Event], id: SurfaceId) -> Option<SurfaceCommit> {
    events.iter().rev().find_map(|e| match e {
        Event::Commit(c) => c.surfaces.iter().find(|s| s.surface == id).cloned(),
        _ => None,
    })
}

fn is_syncobj(fd: &OwnedFd) -> bool {
    std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))
        .is_ok_and(|p| p.as_os_str() == "anon_inode:syncobj_file")
}

/// Pumps until the client's connection died of a protocol error, and returns it.
fn protocol_error(h: &mut Harness, c: &mut Client) -> (String, u32) {
    for _ in 0..100 {
        let _ = c.conn.flush();
        h.pump();
        let _ = c.queue.dispatch_pending(&mut c.state);
        if let Some(guard) = c.queue.prepare_read() {
            let _ = guard.read();
        }
        if let Some(e) = c.conn.protocol_error() {
            return (e.object_interface, e.code);
        }
    }
    panic!("no protocol error");
}

#[test]
fn points_reach_the_stage_and_replaced_cached_commits_release() {
    let Some(tl_fd) = timeline_fd() else {
        eprintln!("skipped: no render node for DRM syncobjs");
        return;
    };
    let mut h = Harness::with_config(config());
    let mut c = h.client(ClientCaps::none());
    let manager = c
        .state
        .g
        .syncobj
        .clone()
        .expect("wp_linux_drm_syncobj_manager_v1");
    let timeline = manager.import_timeline(tl_fd.as_fd(), &c.qh, ());
    let (surface, id) = window(&mut h, &mut c);
    let sync = manager.get_surface(&surface, &c.qh, ());

    let buffer = dmabuf_buffer(&c, 64, 32);
    sync.set_acquire_point(&timeline, 0, 1);
    sync.set_release_point(&timeline, 1, 2);
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let sc = commit_of(&h.take(), id).expect("commit");
    let s = sc.sync.expect("explicit sync");
    assert_eq!((s.acquire.point, s.release.point), (1, (1 << 32) | 2));
    assert!(
        is_syncobj(&s.acquire.timeline) && is_syncobj(&s.release.timeline),
        "plain syncobj fds for the Stage"
    );
    assert!(sc.release_unused.is_empty());

    surface.damage(0, 0, 1, 1);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    assert!(commit_of(&h.take(), id).expect("commit").sync.is_none());

    let child = c.surface();
    let sub = c
        .state
        .g
        .subcompositor
        .as_ref()
        .expect("subcompositor")
        .get_subsurface(&child, &surface, &c.qh, ());
    let child_sync = manager.get_surface(&child, &c.qh, ());
    let tl2_fd = timeline_fd().expect("second timeline");
    let timeline2 = manager.import_timeline(tl2_fd.as_fd(), &c.qh, ());
    for (acquire, release) in [(10u32, 11u32), (12, 13)] {
        let b = dmabuf_buffer(&c, 16, 16);
        child_sync.set_acquire_point(&timeline2, 0, acquire);
        child_sync.set_release_point(&timeline2, 0, release);
        child.attach(Some(&b), 0, 0);
        child.commit();
    }
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let ev = h.take();
    let child_commit = ev.iter().rev().find_map(|e| match e {
        Event::Commit(g) => g
            .surfaces
            .iter()
            .find(|s| s.surface != id && s.sync.is_some())
            .cloned(),
        _ => None,
    });
    let cc = child_commit.expect("the child's commit with its parent");
    let s = cc.sync.expect("child sync");
    assert_eq!((s.acquire.point, s.release.point), (12, 13));
    assert_eq!(
        cc.release_unused
            .iter()
            .map(|p| p.point)
            .collect::<Vec<_>>(),
        vec![11]
    );
    drop(sub);
}

#[test]
fn the_protocol_rules_are_enforced() {
    let Some(tl_fd) = timeline_fd() else {
        eprintln!("skipped: no render node for DRM syncobjs");
        return;
    };
    let mut h = Harness::with_config(config());

    let mut c = h.client(ClientCaps::none());
    let (r, _w) = rustix::pipe::pipe().expect("pipe");
    let _t = c
        .state
        .g
        .syncobj
        .clone()
        .expect("manager")
        .import_timeline(r.as_fd(), &c.qh, ());
    assert_eq!(
        protocol_error(&mut h, &mut c),
        ("wp_linux_drm_syncobj_manager_v1".to_string(), 1)
    );

    let mut c = h.client(ClientCaps::none());
    let manager = c.state.g.syncobj.clone().expect("manager");
    let (surface, _) = window(&mut h, &mut c);
    let _a = manager.get_surface(&surface, &c.qh, ());
    let _b = manager.get_surface(&surface, &c.qh, ());
    assert_eq!(
        protocol_error(&mut h, &mut c),
        ("wp_linux_drm_syncobj_manager_v1".to_string(), 0)
    );

    let mut c = h.client(ClientCaps::none());
    let manager = c.state.g.syncobj.clone().expect("manager");
    let (surface, _) = window(&mut h, &mut c);
    let _s = manager.get_surface(&surface, &c.qh, ());
    surface.attach(Some(&dmabuf_buffer(&c, 8, 8)), 0, 0);
    surface.commit();
    assert_eq!(
        protocol_error(&mut h, &mut c),
        ("wp_linux_drm_syncobj_surface_v1".to_string(), 4)
    );

    let mut c = h.client(ClientCaps::none());
    let manager = c.state.g.syncobj.clone().expect("manager");
    let timeline = manager.import_timeline(tl_fd.as_fd(), &c.qh, ());
    let (surface, _) = window(&mut h, &mut c);
    let s = manager.get_surface(&surface, &c.qh, ());
    s.set_acquire_point(&timeline, 0, 1);
    s.set_release_point(&timeline, 0, 2);
    surface.attach(Some(&c.shm_buffer(8, 8, 0xffff_ffff, 1)), 0, 0);
    surface.commit();
    assert_eq!(
        protocol_error(&mut h, &mut c),
        ("wp_linux_drm_syncobj_surface_v1".to_string(), 2)
    );

    let mut c = h.client(ClientCaps::none());
    let manager = c.state.g.syncobj.clone().expect("manager");
    let timeline = manager.import_timeline(tl_fd.as_fd(), &c.qh, ());
    let (surface, _) = window(&mut h, &mut c);
    let s = manager.get_surface(&surface, &c.qh, ());
    s.set_acquire_point(&timeline, 0, 5);
    s.set_release_point(&timeline, 0, 5);
    surface.attach(Some(&dmabuf_buffer(&c, 8, 8)), 0, 0);
    surface.commit();
    assert_eq!(
        protocol_error(&mut h, &mut c),
        ("wp_linux_drm_syncobj_surface_v1".to_string(), 6)
    );

    let mut c = h.client(ClientCaps::none());
    let manager = c.state.g.syncobj.clone().expect("manager");
    let timeline = manager.import_timeline(tl_fd.as_fd(), &c.qh, ());
    let (surface, _) = window(&mut h, &mut c);
    let s = manager.get_surface(&surface, &c.qh, ());
    s.set_acquire_point(&timeline, 0, 1);
    s.set_release_point(&timeline, 0, 2);
    surface.commit();
    assert_eq!(
        protocol_error(&mut h, &mut c),
        ("wp_linux_drm_syncobj_surface_v1".to_string(), 3)
    );

    let mut h2 = Harness::new();
    let c2 = h2.client(ClientCaps::none());
    assert!(c2.state.g.syncobj.is_none());
}
