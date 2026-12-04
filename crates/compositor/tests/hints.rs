//! Presentation hints that reach the Stage with each commit: tearing control (a fullscreen game
//! accepts tearing) and content type (video, game), both double-buffered with the commit.

mod common;

use common::*;
use lince_compositor::*;
use wayland_client::protocol::wl_surface;
use wayland_protocols::wp::content_type::v1::client::wp_content_type_v1;
use wayland_protocols::wp::tearing_control::v1::client::wp_tearing_control_v1;

fn mapped(h: &mut Harness, c: &mut Client) -> wl_surface::WlSurface {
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
    let b = c.shm_buffer(64, 64, 0xff00_0000, 1);
    surface.attach(Some(&b), 0, 0);
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    h.take();
    std::mem::forget((xdg, tl, b));
    surface
}

fn hints(
    h: &mut Harness,
    c: &mut Client,
    surface: &wl_surface::WlSurface,
) -> (PresentationHint, ContentType) {
    surface.commit();
    h.roundtrip(&mut [&mut *c]);
    h.take()
        .into_iter()
        .rev()
        .find_map(|e| match e {
            Event::Commit(g) => g
                .surfaces
                .last()
                .map(|s| (s.presentation_hint, s.content_type)),
            _ => None,
        })
        .expect("a commit")
}

#[test]
fn tearing_hints_apply_at_the_next_commit_and_revert_when_destroyed() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let surface = mapped(&mut h, &mut c);
    assert_eq!(
        hints(&mut h, &mut c, &surface).0,
        PresentationHint::Vsync,
        "the default"
    );

    let manager = c.state.g.tearing.clone().expect("tearing control manager");
    let tearing = manager.get_tearing_control(&surface, &c.qh, ());
    tearing.set_presentation_hint(wp_tearing_control_v1::PresentationHint::Async);
    assert_eq!(hints(&mut h, &mut c, &surface).0, PresentationHint::Async);
    assert_eq!(
        hints(&mut h, &mut c, &surface).0,
        PresentationHint::Async,
        "it stays"
    );

    tearing.destroy();
    assert_eq!(hints(&mut h, &mut c, &surface).0, PresentationHint::Vsync);

    let again = manager.get_tearing_control(&surface, &c.qh, ());
    again.set_presentation_hint(wp_tearing_control_v1::PresentationHint::Async);
    assert_eq!(hints(&mut h, &mut c, &surface).0, PresentationHint::Async);
    let _second = manager.get_tearing_control(&surface, &c.qh, ());
    let (interface, code) = client_protocol_error(&mut h, &mut c);
    assert_eq!(
        (interface.as_str(), code),
        ("wp_tearing_control_manager_v1", 0),
        "tearing_control_exists"
    );
}

#[test]
fn content_types_reach_the_stage_with_the_commit() {
    let mut h = Harness::new();
    let mut c = h.client(ClientCaps::none());
    let surface = mapped(&mut h, &mut c);
    assert_eq!(hints(&mut h, &mut c, &surface).1, ContentType::None);
    let ct = c
        .state
        .g
        .content_type
        .clone()
        .expect("content type manager")
        .get_surface_content_type(&surface, &c.qh, ());
    ct.set_content_type(wp_content_type_v1::Type::Video);
    assert_eq!(hints(&mut h, &mut c, &surface).1, ContentType::Video);
    ct.set_content_type(wp_content_type_v1::Type::Game);
    assert_eq!(
        hints(&mut h, &mut c, &surface),
        (PresentationHint::Vsync, ContentType::Game)
    );
    ct.destroy();
    assert_eq!(
        hints(&mut h, &mut c, &surface).1,
        ContentType::None,
        "destroying the object resets it"
    );
}
