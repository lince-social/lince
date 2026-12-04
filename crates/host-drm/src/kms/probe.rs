//! The read-only probe: what a KMS device offers, read without DRM master inside a running
//! session (connectors, modes, CRTCs, planes with their `IN_FORMATS`, properties, caps), and a
//! summary for people. It never sets a mode, commits, forces a connector probe or holds master.

use super::device::KmsDevice;
use super::formats::{fourcc_name, modifier_name};
use super::model::{KmsSnapshot, PlaneKind};
use super::real::DrmDevice;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

/// The card nodes of this machine (`/dev/dri/card*`), sorted.
pub fn card_nodes() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir("/dev/dri")
        .map(|d| {
            d.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("card"))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Reads a device's resources without master and without forcing a connector probe.
pub fn probe(path: &Path) -> io::Result<(KmsSnapshot, (u32, u32))> {
    let dev = DrmDevice::open_for_probe(path)?;
    let node = dev.node()?;
    let snap = dev.snapshot(false)?;
    Ok((snap, node))
}

/// A copy of a snapshot fit for a fixture: blob-valued properties that identify the hardware
/// unit (the EDID) are zeroed.
pub fn without_identity(snap: &KmsSnapshot) -> KmsSnapshot {
    let mut s = snap.clone();
    for c in &mut s.connectors {
        for p in &mut c.props.0 {
            if p.name == "EDID" || p.name == "PATH" || p.name == "TILE" {
                p.value = 0;
            }
        }
    }
    s
}

/// A readable summary of a snapshot.
pub fn summary(path: &Path, node: (u32, u32), snap: &KmsSnapshot) -> String {
    let mut s = String::new();
    let c = &snap.caps;
    let _ = writeln!(
        s,
        "{} (char {}:{}) driver {}",
        path.display(),
        node.0,
        node.1,
        snap.driver
    );
    let _ = writeln!(
        s,
        "  caps: cursor {}x{}, addfb2 modifiers {}, monotonic timestamps {}, crtc in vblank event {}, async flip {}, atomic async flip {}, prime {:#x}",
        c.cursor_width,
        c.cursor_height,
        c.addfb2_modifiers,
        c.timestamp_monotonic,
        c.crtc_in_vblank_event,
        c.async_page_flip,
        c.atomic_async_page_flip,
        c.prime
    );
    for conn in &snap.connectors {
        let _ = writeln!(
            s,
            "  connector {} {} {:?} {}x{} mm, {} modes, encoder {}, vrr_capable {}",
            conn.id,
            conn.name,
            conn.connection,
            conn.mm[0],
            conn.mm[1],
            conn.modes.len(),
            conn.encoder,
            conn.vrr_capable()
        );
        for m in conn.modes.iter().take(8) {
            let _ = writeln!(
                s,
                "    {}{} clock {} kHz, period {} ns",
                m.label(),
                if m.is_preferred() { " preferred" } else { "" },
                m.clock,
                m.period_ns()
            );
        }
        let names: Vec<&str> = conn.props.0.iter().map(|p| p.name.as_str()).collect();
        let _ = writeln!(s, "    props: {}", names.join(", "));
    }
    for e in &snap.encoders {
        let _ = writeln!(
            s,
            "  encoder {} type {} crtc {} possible {:#b}",
            e.id, e.kind, e.crtc, e.possible_crtcs
        );
    }
    for crtc in &snap.crtcs {
        let names: Vec<&str> = crtc.props.0.iter().map(|p| p.name.as_str()).collect();
        let _ = writeln!(
            s,
            "  crtc {} index {} active {} mode {} props: {}",
            crtc.id,
            crtc.index,
            crtc.is_active(),
            crtc.mode
                .as_ref()
                .map_or_else(|| "none".into(), |m| m.label()),
            names.join(", ")
        );
    }
    for p in &snap.planes {
        let kind = match p.kind {
            PlaneKind::Primary => "primary",
            PlaneKind::Cursor => "cursor",
            PlaneKind::Overlay => "overlay",
        };
        let _ = writeln!(
            s,
            "  plane {} {} possible {:#b} crtc {} fb {}",
            p.id,
            kind,
            p.possible_crtcs,
            p.crtc,
            if p.fb != 0 { "set" } else { "none" }
        );
        for f in p.in_formats.iter().filter(|f| {
            [
                super::formats::XRGB8888,
                super::formats::ARGB8888,
                super::formats::XRGB2101010,
            ]
            .contains(&f.fourcc)
        }) {
            let mods: Vec<String> = f.modifiers.iter().map(|&m| modifier_name(m)).collect();
            let _ = writeln!(s, "    {}: {}", fourcc_name(f.fourcc), mods.join(", "));
        }
        let names: Vec<&str> = p.props.0.iter().map(|p| p.name.as_str()).collect();
        let _ = writeln!(s, "    props: {}", names.join(", "));
    }
    s
}
