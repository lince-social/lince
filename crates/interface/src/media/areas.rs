use lince_content::{
    reactive::{RtExt, Signal},
    vocab::ItemId,
    world::{ShellEvent, World},
};
use lince_media_components::area::Sounds;
use lince_scene::{Text, Value};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

#[derive(Default)]
struct Registry(RefCell<HashMap<ItemId, Signal<Sounds>>>);

pub fn install(w: &mut World) {
    let registry = Rc::new(Registry::default());
    w.set_ext(registry.clone());
    w.set_ext(Rc::new(lince_component_hosts::AreaSounds(Rc::new(
        move |w, parent, item| {
            if let Some(state) = registry.0.borrow().get(&item).copied() {
                lince_media_components::area::controls(w, parent, item, state);
            }
        },
    ))));
}

pub fn remember(
    w: &mut World,
    item: ItemId,
    saved: &[(Text, Value)],
    spec: Signal<lince_workspace::areas::Spec>,
) {
    let Some(registry) = w.ext::<Registry>() else {
        return;
    };
    let mut sounds = Sounds::default();
    for (key, val) in saved {
        match (key.as_ref(), val) {
            ("area.sound.enter", Value::Text(path))
                if super::super::adapter::media::valid_path(path) =>
            {
                sounds.enter = path.clone()
            }
            ("area.sound.leave", Value::Text(path))
                if super::super::adapter::media::valid_path(path) =>
            {
                sounds.leave = path.clone()
            }
            ("area.sound.volume", Value::Float(gain)) if (0.0..=1.).contains(gain) => {
                sounds.gain = *gain as f32
            }
            _ => {}
        }
    }
    sounds.enabled = saved
        .iter()
        .find_map(|(key, value)| match (key.as_ref(), value) {
            ("area.sound.enabled", Value::Bool(on)) => Some(*on),
            _ => None,
        })
        .unwrap_or_else(|| !sounds.enter.is_empty() || !sounds.leave.is_empty());
    let scope = w.kept_scope(item);
    w.within(scope, |w| {
        let sounds = w.signal(sounds);
        let note = w.signal(Arc::<str>::from(""));
        registry.0.borrow_mut().insert(item, sounds);
        let previous = [(None, Arc::<str>::from("")), (None, Arc::<str>::from(""))];
        w.on_shell(Rc::new({
            let previous = RefCell::new(previous);
            move |w, event| {
                let ShellEvent::AreaCrossing {
                    item: mover,
                    change,
                } = event
                else {
                    return;
                };
                if change.held || *mover == item || !w.peek(spec).is_some_and(|s| s.enabled) {
                    return;
                }
                let Some(area) = w.area_id(item, 0) else {
                    return;
                };
                let Some(sound) = w.peek(sounds) else { return };
                if !sound.enabled {
                    return;
                }
                let mut seen = previous.borrow_mut();
                for (index, (areas, path)) in
                    [(&change.entered, sound.enter), (&change.left, sound.leave)]
                        .into_iter()
                        .enumerate()
                {
                    if !areas.contains(&area)
                        || path.is_empty()
                        || seen
                            .iter()
                            .any(|(tick, p)| *tick == Some(change.tick) && *p == path)
                    {
                        continue;
                    }
                    seen[index] = (Some(change.tick), path.clone());
                    lince_media_components::area::preview(w, item, &path, sound.gain, note);
                }
            }
        }));
        w.on_cleanup(move |_| {
            registry.0.borrow_mut().remove(&item);
        });
    });
}

pub fn settings(w: &World, item: ItemId) -> Vec<(Text, Value)> {
    let Some(registry) = w.ext::<Registry>() else {
        return vec![];
    };
    let Some(s) = registry.0.borrow().get(&item).and_then(|s| w.peek(*s)) else {
        return vec![];
    };
    if s == Sounds::default() {
        return vec![];
    }
    vec![
        ("area.sound.enabled".into(), Value::Bool(s.enabled)),
        ("area.sound.enter".into(), Value::Text(s.enter)),
        ("area.sound.leave".into(), Value::Text(s.leave)),
        ("area.sound.volume".into(), Value::Float(f64::from(s.gain))),
    ]
}
