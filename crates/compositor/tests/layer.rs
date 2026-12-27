mod common;

use common::*;
use lince_compositor::*;
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

#[test]
fn a_bar_reserves_its_exclusive_zone() {
    let mut h = Harness::new();
    let unprivileged = h.client(ClientCaps::none());
    assert!(
        !unprivileged
            .state
            .g
            .names
            .iter()
            .any(|n| n == "zwlr_layer_shell_v1"),
        "hidden without the capability"
    );
    let mut c = h.client(ClientCaps {
        layer_shell: true,
        ..ClientCaps::none()
    });
    let shell = c
        .state
        .g
        .layer_shell
        .clone()
        .expect("layer shell for the bar");
    let output = c.state.g.output.clone().expect("wl_output");

    let s = c.surface();
    let ls = shell.get_layer_surface(
        &s,
        Some(&output),
        zwlr_layer_shell_v1::Layer::Top,
        "bar".into(),
        &c.qh,
        (),
    );
    use zwlr_layer_surface_v1::Anchor;
    ls.set_size(0, 32);
    ls.set_anchor(Anchor::Top | Anchor::Left | Anchor::Right);
    ls.set_exclusive_zone(32);
    s.commit();
    h.roundtrip(&mut [&mut c]);

    let events = h.take();
    let id = newest_surface(&events, c.id).expect("surface");
    assert!(events.iter().any(|e| matches!(e,
        Event::LayerCreated { surface, output, layer: Layer::Top, namespace } if *surface == id && *output == h.output && namespace == "bar")));
    let (serial, w, hgt) = *c.state.layer_configures.last().expect("layer configure");
    assert_eq!((w, hgt), (1920, 32));
    assert!(events.iter().any(|e| matches!(e,
        Event::LayerPlaced { surface, rect, exclusive_zone: 32, .. } if *surface == id && *rect == Rect::new(0, 0, 1920, 32))));
    assert_eq!(
        h.comp.usable_area(h.output),
        Some(Rect::new(0, 0, 1920, 1080))
    );

    ls.ack_configure(serial);
    let b = c.shm_buffer(1920, 32, 0xff10_1010, 1);
    s.attach(Some(&b), 0, 0);
    s.damage_buffer(0, 0, 1920, 32);
    s.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Mapped { surface, role: Role::Layer } if *surface == id))
    );
    assert!(events.iter().any(|e| matches!(e,
        Event::UsableAreaChanged { output, area } if *output == h.output && *area == Rect::new(0, 32, 1920, 1048))));
    assert_eq!(
        h.comp.usable_area(h.output),
        Some(Rect::new(0, 32, 1920, 1048))
    );

    ls.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive);
    s.commit();
    h.roundtrip(&mut [&mut c]);
    assert!(h.take().iter().any(|e| matches!(e,
        Event::LayerPlaced { surface, keyboard: KeyboardInteractivity::Exclusive, rect, .. }
        if *surface == id && *rect == Rect::new(0, 0, 1920, 32))));

    let mut desc = output_desc();
    desc.mode = [1280, 720];
    h.comp.update_output(h.output, desc);
    h.deliver(&mut [&mut c]);
    assert_eq!(
        c.state.layer_configures.last().map(|c| (c.1, c.2)),
        Some((1280, 32))
    );
    assert_eq!(
        h.comp.usable_area(h.output),
        Some(Rect::new(0, 32, 1280, 688))
    );

    ls.destroy();
    s.destroy();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::LayerDestroyed { surface } if *surface == id))
    );
    assert!(events.iter().any(|e| matches!(e,
        Event::UsableAreaChanged { area, .. } if *area == Rect::new(0, 0, 1280, 720))));
}

#[test]
fn a_layer_surface_without_output_goes_to_the_active_one() {
    let mut h = Harness::new();
    let second = h.comp.add_output(OutputDesc {
        name: "TEST-2".into(),
        mode: [1366, 768],
        ..output_desc()
    });
    h.comp.set_active_output(second);
    let mut c = h.client(ClientCaps::all());
    let shell = c.state.g.layer_shell.clone().expect("layer shell");
    let s = c.surface();
    let ls = shell.get_layer_surface(
        &s,
        None,
        zwlr_layer_shell_v1::Layer::Overlay,
        "notify".into(),
        &c.qh,
        (),
    );
    use zwlr_layer_surface_v1::Anchor;
    ls.set_size(300, 80);
    ls.set_anchor(Anchor::Top | Anchor::Right);
    ls.set_margin(10, 10, 0, 0);
    s.commit();
    h.roundtrip(&mut [&mut c]);
    let events = h.take();
    let id = newest_surface(&events, c.id).expect("surface");
    assert!(events.iter().any(|e| matches!(e, Event::LayerCreated { surface, output, .. } if *surface == id && *output == second)));
    assert_eq!(
        c.state.layer_configures.last().map(|c| (c.1, c.2)),
        Some((300, 80))
    );
    assert!(events.iter().any(|e| matches!(e,
        Event::LayerPlaced { surface, rect, .. } if *surface == id && *rect == Rect::new(1366 - 10 - 300, 10, 300, 80))));
}
