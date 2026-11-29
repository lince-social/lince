// non-lean-yet
// Scope: mod accessibility, mod accessibility_bounds, mod android, mod app.
// BeautifulRust: No site flagged by this pass. Check contracts and feature coverage.

#![recursion_limit = "256"]

#[cfg(target_os = "android")]
mod accessibility;
#[cfg(any(target_os = "android", test))]
mod accessibility_bounds;
#[cfg(target_os = "android")]
mod android;
pub mod app;
pub mod attachments;
mod body;
pub mod connection;
mod images;
mod kanban;
mod knowledge;
mod location;
mod map;
pub mod navigation;
mod organ;
mod pages;
pub mod picker;
pub mod profiles;
mod qr;
pub mod record;
mod safe_area;
mod scroll;
pub mod session;
#[cfg(all(target_os = "android", feature = "android-smoke", debug_assertions))]
mod smoke;
pub mod storage;
mod transport;
pub mod views;
mod visibility;
pub mod workflows;

pub fn run(directory: std::path::PathBuf) {
    use bevy::prelude::*;
    let plugins = DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "Lince Mobile".into(),
            resolution: (430, 820).into(),
            ..default()
        }),
        ..default()
    });
    #[cfg(all(
        target_os = "android",
        target_arch = "x86_64",
        feature = "android-smoke",
        debug_assertions
    ))]
    let plugins = {
        use bevy::render::{
            RenderPlugin,
            settings::{InstanceFlags, RenderCreation, WgpuSettings},
        };
        let mut settings = WgpuSettings::default();
        settings.instance_flags.remove(InstanceFlags::DEBUG);
        plugins.set(RenderPlugin {
            render_creation: RenderCreation::Automatic(Box::new(settings)),
            ..default()
        })
    };
    App::new()
        .insert_resource(app::Mobile::new(directory))
        .insert_resource(bevy::winit::WinitSettings {
            focused_mode: bevy::winit::UpdateMode::reactive_low_power(
                std::time::Duration::from_secs(1),
            ),
            unfocused_mode: bevy::winit::UpdateMode::reactive_low_power(
                std::time::Duration::from_secs(5),
            ),
        })
        .add_plugins(plugins)
        .add_plugins((
            lince_mobile_presentation::theme::TypographyPlugin,
            lince_mobile_presentation::controls::editing::TextEditingPlugin,
            bevy::input_focus::tab_navigation::TabNavigationPlugin,
            app::MobilePlugin,
            location::LocationPlugin,
            visibility::VisibilityPlugin,
            scroll::ScrollPlugin,
            kanban::KanbanPlugin,
            lince_mobile_presentation::map_view::MapRendererPlugin,
            map::MapPlugin,
        ))
        .run();
}
