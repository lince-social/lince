// non-lean-yet
// Scope: static ENABLED, struct Snapshot, fn modal, fn within_modal.
// BeautifulRust (baseline lines):
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 93, 161.

use crate::app::{ButtonIntent, Content, Input};
use bevy::{prelude::*, text::EditableText};
use std::sync::atomic::{AtomicBool, Ordering};

pub static ENABLED: AtomicBool = AtomicBool::new(false);

#[derive(Resource, Default)]
pub struct Snapshot(String);

fn modal(world: &mut World) -> Option<Entity> {
    crate::accessibility_bounds::modal(world)
}

fn within_modal(world: &World, entity: Entity, modal: Option<Entity>) -> bool {
    let Some(modal) = modal else { return true };
    let mut current = entity;
    loop {
        if current == modal {
            return true;
        }
        let Some(parent) = world.get::<ChildOf>(current) else {
            return false;
        };
        current = parent.parent();
    }
}

pub fn publish(world: &mut World) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let Some(window) = world.query::<&Window>().iter(world).next() else {
        return;
    };
    let screen = Vec2::new(
        window.physical_width() as f32,
        window.physical_height() as f32,
    );
    let modal = modal(world);
    let mut items = Vec::new();
    for entity in world
        .query_filtered::<Entity, (With<ComputedNode>, With<UiGlobalTransform>)>()
        .iter(world)
    {
        if !within_modal(world, entity, modal) {
            continue;
        }
        let (kind, label, password) = if let Some(input) = world.get::<Input>(entity) {
            let password = input.key == "login/password";
            let value = if password {
                String::new()
            } else {
                world
                    .get::<EditableText>(entity)
                    .map(|text| text.value().to_string())
                    .unwrap_or_default()
            };
            ("edit", format!("{}: {value}", input.title), password)
        } else if let Some(input) = world.get::<lince_mobile_presentation::controls::Editor>(entity)
        {
            let value = if input.secret {
                String::new()
            } else {
                world
                    .get::<EditableText>(entity)
                    .map(|text| text.value().to_string())
                    .unwrap_or_default()
            };
            ("edit", format!("{}: {value}", input.title), input.secret)
        } else if world.get::<bevy::ui_widgets::Button>(entity).is_some() {
            let label = world
                .get::<Children>(entity)
                .map(|children| {
                    children
                        .iter()
                        .filter_map(|child| world.get::<Text>(child))
                        .map(|text| text.0.as_str())
                        .collect::<String>()
                })
                .unwrap_or_default();
            ("button", label, false)
        } else if let Some(text) = world.get::<Text>(entity) {
            if world.get::<ChildOf>(entity).is_some_and(|parent| {
                world
                    .get::<bevy::ui_widgets::Button>(parent.parent())
                    .is_some()
                    || world
                        .get::<lince_mobile_presentation::controls::Editor>(parent.parent())
                        .is_some()
                    || world.get::<Input>(parent.parent()).is_some()
            }) {
                continue;
            }
            let mut label = text.0.clone();
            if let Some(children) = world.get::<Children>(entity) {
                for child in children.iter() {
                    if let Some(span) = world.get::<TextSpan>(child) {
                        label.push_str(&span.0);
                    }
                }
            }
            ("text", label, false)
        } else {
            continue;
        };
        if label.is_empty() {
            continue;
        }
        let Some(bounds) = crate::accessibility_bounds::clipped(world, entity, screen) else {
            continue;
        };
        items.push(serde_json::json!({"token":entity.to_bits().to_string(),"kind":kind,"label":label,"password":password,"bounds":[bounds.min.x,bounds.min.y,bounds.max.x,bounds.max.y]}));
    }
    items.sort_by(|a, b| {
        a["bounds"][1]
            .as_f64()
            .partial_cmp(&b["bounds"][1].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                a["bounds"][0]
                    .as_f64()
                    .partial_cmp(&b["bounds"][0].as_f64())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    let encoded = serde_json::Value::Array(items).to_string();
    if world.resource::<Snapshot>().0 == encoded {
        return;
    }
    if crate::android::accessibility_snapshot(&encoded).is_ok() {
        world.resource_mut::<Snapshot>().0 = encoded;
    }
}

pub fn activate(world: &mut World, token: u64, action: i32) {
    let modal = modal(world);
    if action == 4096 || action == 8192 {
        for (entity, node, mut scroll, content) in world
            .query::<(Entity, &ComputedNode, &mut ScrollPosition, Option<&Content>)>()
            .iter_mut(world)
        {
            if !modal.map_or(content.is_some(), |modal| modal == entity) {
                continue;
            }
            let direction = if action == 4096 { 1.0 } else { -1.0 };
            let maximum =
                ((node.content_size().y - node.size().y) * node.inverse_scale_factor()).max(0.0);
            scroll.0.y = (scroll.0.y
                + direction * node.size().y * node.inverse_scale_factor() * 0.7)
                .clamp(0.0, maximum);
        }
        return;
    }
    if action != 16 {
        return;
    }
    let entity = Entity::from_bits(token);
    if !within_modal(world, entity, modal) {
        return;
    }
    if let Some(button) = world.get::<ButtonIntent>(entity) {
        let intent = button.0.clone();
        crate::app::queue_intent(world, intent);
    } else if world.get::<bevy::ui_widgets::Button>(entity).is_some() {
        world.trigger(bevy::ui_widgets::Activate { entity });
    } else if let (Some(editor), Some(text)) = (
        world.get::<lince_mobile_presentation::controls::Editor>(entity),
        world.get::<EditableText>(entity),
    ) {
        crate::android::open_shared_editor(
            entity,
            editor,
            text,
            &world.resource::<crate::app::Mobile>().scope_key(),
        );
    } else if let (Some(input), Some(text)) = (
        world.get::<Input>(entity),
        world.get::<EditableText>(entity),
    ) {
        crate::android::open_editor(
            input,
            text,
            &world.resource::<crate::app::Mobile>().scope_key(),
        );
    }
}
