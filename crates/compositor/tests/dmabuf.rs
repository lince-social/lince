//! linux-dmabuf v4: the feedback carries exactly the Stage's verified formats and main device;
//! buffers in those formats are accepted and described plainly; others fail; the feedback can be
//! replaced at run time. Memfds stand in for GPU buffers (the compositor never touches the pixels).

mod common;

use std::collections::BTreeMap;
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;

use common::*;
use lince_compositor::*;
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1;

const AR24: u32 = u32::from_le_bytes(*b"AR24");
const XR24: u32 = u32::from_le_bytes(*b"XR24");
const LINEAR: u64 = 0;
const X_TILED: u64 = 0x0100_0000_0000_0001;
const DEV: u64 = (226 << 8) | 128;

fn config() -> Config {
    let mut formats = BTreeMap::new();
    formats.insert(AR24, vec![LINEAR]);
    formats.insert(XR24, vec![LINEAR, X_TILED]);
    Config {
        dmabuf: Some(DmabufConfig::new(DEV, formats)),
        ..Config::default()
    }
}

/// Reads the feedback's format table: (fourcc, modifier) pairs.
fn format_table(c: &Client) -> Vec<(u32, u64)> {
    let (fd, size) = c.state.fb_format_table.as_ref().expect("format table");
    let mut buf = vec![0u8; *size as usize];
    let n = rustix::io::pread(fd.as_fd(), &mut buf, 0).expect("read table");
    assert_eq!(n, buf.len());
    buf.as_chunks::<16>()
        .0
        .iter()
        .map(|e| {
            let fourcc = u32::from_ne_bytes([e[0], e[1], e[2], e[3]]);
            let modifier =
                u64::from_ne_bytes([e[8], e[9], e[10], e[11], e[12], e[13], e[14], e[15]]);
            (fourcc, modifier)
        })
        .collect()
}

fn memfd(size: u64) -> std::os::fd::OwnedFd {
    let fd =
        rustix::fs::memfd_create("fake-dmabuf", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
    rustix::fs::ftruncate(&fd, size).expect("ftruncate");
    fd
}

#[test]
fn feedback_formats_and_buffers() {
    let mut h = Harness::with_config(config());
    let mut c = h.client(ClientCaps::none());
    let dmabuf = c.state.g.dmabuf.clone().expect("zwp_linux_dmabuf_v1 v4");
    let _fb = dmabuf.get_default_feedback(&c.qh, ());
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.fb_done, 1);
    assert_eq!(
        c.state.fb_main_device,
        DEV.to_ne_bytes().to_vec(),
        "main device is the Stage's"
    );
    let table = format_table(&c);
    let mut offered: Vec<(u32, u64)> = c
        .state
        .fb_tranches
        .iter()
        .flatten()
        .map(|i| table[*i as usize])
        .collect();
    offered.sort();
    offered.dedup();
    assert_eq!(
        offered,
        vec![(AR24, LINEAR), (XR24, LINEAR), (XR24, X_TILED)],
        "exactly the verified formats"
    );

    let (surface, xdg, _tl) = c.toplevel();
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let serial = h
        .comp
        .configure_toplevel(id, &ToplevelConfigure::default())
        .expect("configure");
    h.deliver(&mut [&mut c]);
    xdg.ack_configure(serial.0);

    let fd = memfd(256 * 32);
    let params = dmabuf.create_params(&c.qh, ());
    params.add(fd.as_fd(), 0, 0, 256, (LINEAR >> 32) as u32, LINEAR as u32);
    let buffer = params.create_immed(
        64,
        32,
        AR24,
        zwp_linux_buffer_params_v1::Flags::empty(),
        &c.qh,
        BufTag(1),
    );
    surface.attach(Some(&buffer), 0, 0);
    surface.damage_buffer(0, 0, 64, 32);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    let sc = events
        .iter()
        .find_map(|e| match e {
            Event::Commit(g) => g.surfaces.iter().find(|s| s.surface == id).cloned(),
            _ => None,
        })
        .expect("commit");
    let BufferUpdate::New(b) = &sc.buffer else {
        panic!("new buffer expected")
    };
    let BufferContent::Dmabuf(d) = &b.content else {
        panic!("dmabuf expected, got {:?}", b.content)
    };
    assert_eq!(
        (d.fourcc, d.width, d.height, d.modifier, d.y_inverted),
        (AR24, 64, 32, LINEAR, false)
    );
    assert_eq!(d.planes.len(), 1);
    assert_eq!((d.planes[0].offset, d.planes[0].stride), (0, 256));
    let ino = |f: &std::os::fd::OwnedFd| {
        std::fs::File::from(f.try_clone().expect("dup"))
            .metadata()
            .expect("stat")
            .ino()
    };
    assert_eq!(ino(&d.planes[0].fd), ino(&fd));
    assert!(d.export_read_fence().is_err());

    let params = dmabuf.create_params(&c.qh, ());
    params.add(
        fd.as_fd(),
        0,
        0,
        256,
        (X_TILED >> 32) as u32,
        X_TILED as u32,
    );
    params.create(64, 32, AR24, zwp_linux_buffer_params_v1::Flags::empty());
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.dmabuf_failed, 1);
    assert!(c.state.dmabuf_created.is_empty());

    let params = dmabuf.create_params(&c.qh, ());
    params.add(
        fd.as_fd(),
        0,
        0,
        256,
        (X_TILED >> 32) as u32,
        X_TILED as u32,
    );
    params.create(64, 32, XR24, zwp_linux_buffer_params_v1::Flags::YInvert);
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.dmabuf_created.len(), 1);
    let created = c.state.dmabuf_created[0].clone();
    surface.attach(Some(&created), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    let y_inverted = events.iter().find_map(|e| match e {
        Event::Commit(g) => g.surfaces.iter().find_map(|s| match &s.buffer {
            BufferUpdate::New(Buffer {
                content: BufferContent::Dmabuf(d),
                ..
            }) => Some((d.modifier, d.y_inverted)),
            _ => None,
        }),
        _ => None,
    });
    assert_eq!(y_inverted, Some((X_TILED, true)));
}

#[test]
fn feedback_can_be_set_after_start() {
    let mut h = Harness::new();
    let c = h.client(ClientCaps::none());
    assert!(
        c.state.g.dmabuf.is_none(),
        "no GPU buffers before the Stage knows its device"
    );
    let mut formats = BTreeMap::new();
    formats.insert(XR24, vec![LINEAR]);
    h.comp
        .set_dmabuf_feedback(DmabufConfig::new(DEV, formats))
        .expect("feedback");
    h.pump();
    let mut c2 = h.client(ClientCaps::none());
    let dmabuf = c2
        .state
        .g
        .dmabuf
        .clone()
        .expect("dmabuf global after set_dmabuf_feedback");
    let _fb = dmabuf.get_default_feedback(&c2.qh, ());
    h.roundtrip(&mut [&mut c2]);
    let table = format_table(&c2);
    assert_eq!(table, vec![(XR24, LINEAR)]);

    let mut formats = BTreeMap::new();
    formats.insert(XR24, vec![LINEAR, X_TILED]);
    h.comp
        .set_dmabuf_feedback(DmabufConfig::new(DEV, formats))
        .expect("feedback");
    h.deliver(&mut [&mut c2]);
    assert_eq!(c2.state.fb_done, 2);
    let mut table = format_table(&c2);
    table.sort();
    assert_eq!(table, vec![(XR24, LINEAR), (XR24, X_TILED)]);
}

#[test]
fn surface_feedback_prefers_scanout_while_the_stage_could_scan_out() {
    let mut h = Harness::with_config(config());
    let mut c = h.client(ClientCaps::none());
    let dmabuf = c.state.g.dmabuf.clone().expect("zwp_linux_dmabuf_v1 v4");
    let surface = c.surface();
    h.roundtrip(&mut [&mut c]);
    let id = newest_surface(&h.take(), c.id).expect("surface");
    let _fb = dmabuf.get_surface_feedback(&surface, &c.qh, ());
    h.roundtrip(&mut [&mut c]);
    assert_eq!(c.state.fb_done, 1);
    let flags = |c: &Client, batch: u32| {
        c.state
            .fb_tranche_flags
            .iter()
            .filter(|(d, _)| *d == batch)
            .map(|(_, f)| *f)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        flags(&c, 0),
        vec![0],
        "the default feedback: one tranche, not scan-out"
    );

    let mut plane = BTreeMap::new();
    plane.insert(XR24, vec![LINEAR, 0x0100_0000_0000_0002]);
    plane.insert(u32::from_le_bytes(*b"NV12"), vec![LINEAR]);
    h.comp
        .set_surface_dmabuf_feedback(
            id,
            Some(vec![DmabufTranche {
                target_device: DEV,
                scanout: true,
                formats: plane,
            }]),
        )
        .expect("feedback");
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.fb_done, 2);
    assert_eq!(
        flags(&c, 1),
        vec![1, 0],
        "scan-out tranche first, then the default one"
    );
    assert_eq!(
        c.state.fb_tranches[1].len(),
        1,
        "the scan-out tranche keeps linear XR24 only"
    );

    h.comp
        .set_surface_dmabuf_feedback(id, None)
        .expect("feedback");
    h.deliver(&mut [&mut c]);
    assert_eq!(c.state.fb_done, 3);
    assert_eq!(flags(&c, 2), vec![0]);
}
