//! The built-in components (`lince-components`) on the saved scene's native items: each item gets the
//! builder of its kind (`Components::builder`), and a Protein Area's definition comes from its saved
//! settings.

use std::rc::Rc;
use std::sync::Arc;

use lince_components::card::{self, CardDef, Fit, Property};
use lince_components::protein::{ProteinDef, View};
use lince_components::{Components, Kind};
use lince_content::content::Content;
use lince_content::world::World;
use lince_scene::{Pid, Scene, Value as SceneValue};

use crate::bus::SubId;

/// The card fields of a relation view whose Area names none (`area.card`).
const DEFAULT_CARD: [&str; 3] = ["head", "quantity", "kind"];

/// A Protein Area's definition from its saved settings: its query (`area.protein`), its view
/// (`area.layout`: `relation`), its cards' fields (`area.card`, a list of field names), each card
/// sized to its members' natural size.
pub fn protein_def(scene: &Scene, area: Pid, sub: SubId, member: [f32; 2]) -> Option<ProteinDef> {
    let title = scene
        .placements
        .get(&area)
        .map(|p| p.summary.title.to_string())
        .unwrap_or_default();
    protein_def_of(
        &title,
        |key| scene.settings.get(&(area, key.into())),
        sub,
        member,
    )
}

/// [`protein_def`] from an Area's title and a reader of its settings (an Area being added, whose
/// settings are not in the scene yet).
pub fn protein_def_of<'a>(
    title: &str,
    setting: impl Fn(&str) -> Option<&'a SceneValue>,
    sub: SubId,
    member: [f32; 2],
) -> Option<ProteinDef> {
    let query = match setting("area.protein") {
        Some(SceneValue::Text(q)) => q.to_string(),
        _ => return None,
    };
    let mut def = ProteinDef::new(title, &query, sub);
    def.view = match setting("area.layout") {
        Some(SceneValue::Text(t)) if &**t == "relation" => View::Relation,
        _ => View::Cards,
    };
    let names: Vec<String> = match setting("area.card") {
        Some(SceneValue::List(l)) => l
            .iter()
            .filter_map(|v| {
                if let SceneValue::Text(t) = v {
                    Some(t.to_string())
                } else {
                    None
                }
            })
            .collect(),
        _ => DEFAULT_CARD.iter().map(|s| s.to_string()).collect(),
    };
    def.card = card_for(&names, member);
    def.arrows = def.view == View::Relation;
    if let Some(SceneValue::List(l)) = setting(crate::areas::BACKGROUND)
        && let [r, g, b, a] = &l[..]
        && let (SceneValue::Int(r), SceneValue::Int(g), SceneValue::Int(b), SceneValue::Int(a)) =
            (r, g, b, a)
    {
        let byte = |v: &i64| u8::try_from(*v).unwrap_or(255);
        def.colour = Some(lince_content::style::rgba(
            byte(r),
            byte(g),
            byte(b),
            byte(a),
        ));
    }
    if let Some(SceneValue::Text(saved)) = setting("area.presentation") {
        lince_components::protein::apply_json(&mut def, saved);
    }
    Some(def)
}

/// A template card of `fields` that fits `size`: the card's padding (12) and gaps (4) come off,
/// and each property gets an equal line, clipped (24 at least, the component's minimum).
pub fn card_for(fields: &[String], size: [f32; 2]) -> CardDef {
    let n = fields.len().clamp(1, 32);
    let line = ((size[1] - 24.0 - 8.0 * (n as f32 - 1.0)) / n as f32).max(24.0);
    let inner = (size[0] - 24.0).max(24.0);
    let properties = fields
        .iter()
        .take(n)
        .map(|f| Property {
            size: [inner, line],
            fit: Fit::Clip,
            ..Property::text(f)
        })
        .collect();
    CardDef {
        width: size[0].clamp(80.0, 8_000.0),
        properties,
        delete: false,
    }
}

/// Installs the components in Content and gives the relation view's items their builders: the Area
/// itself (`area`: its item and title) and member cards the program placed (item, Record,
/// title), each a template card of the Area's definition bound to its Record.
///
/// With an Area item, the Area is declared: its data binding (its query, its graph arrangement,
/// its cards spawned through the Stage, the arrows) is made now, so an Area seen only at Summary
/// still places its cards (P-27). Without one, the program holds the query for the cards it
/// placed.
pub fn install_relation(
    c: &mut Content,
    def: &ProteinDef,
    area: Option<(u32, &str)>,
    members: &[(u32, u64, String)],
) -> Components {
    let components = Components::install(&mut c.w);
    match area {
        Some((item, title)) => {
            components.declare(&mut c.w, item, title, Kind::ProteinArea(def.clone()))
        }
        None => {
            c.w.subscribe(def.sub, Arc::from(&*def.query), crate::bus::everything())
        }
    }
    let tpl = card::compile(&mut c.w, &def.card, None);
    for (item, record, title) in members {
        c.w.add_item(
            *item,
            title,
            Rc::new(move |w: &mut World, it, root| {
                if let Some(r) = w.items.get(&it).and_then(|i| i.record) {
                    w.instantiate(tpl, root, r);
                }
            }),
        );
        if let Some(i) = c.w.items.get_mut(item) {
            i.record = Some(*record);
        }
    }
    components
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_relation_cards_fit_their_natural_size() {
        let def = card_for(
            &DEFAULT_CARD
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
            crate::fixtures::CARD,
        );
        assert_eq!(def.width, 280.0);
        assert_eq!(def.properties.len(), 3);
        let height = 24.0 + def.properties.iter().map(|p| p.size[1]).sum::<f32>() + 4.0 * 2.0;
        assert!(height <= crate::fixtures::CARD[1], "{height}");
        assert!(
            def.properties
                .iter()
                .all(|p| p.fit == Fit::Clip && p.size[0] == 256.0)
        );
        let many: Vec<String> = (0..10).map(|i| format!("f{i}")).collect();
        assert!(
            card_for(&many, crate::fixtures::CARD)
                .properties
                .iter()
                .all(|p| p.size[1] == 24.0)
        );
    }

    #[test]
    fn the_fixture_relation_view_is_a_relation_protein_area() {
        let mut scene = Scene::new();
        for batch in crate::fixtures::scene_batches(&[], 1) {
            for op in &batch.ops {
                scene.apply(op).expect("the fixture applies");
            }
        }
        let rel = crate::e2e::relation(&scene).expect("a relation view");
        let def = protein_def(&scene, rel.area, 1, crate::fixtures::CARD).expect("a Protein Area");
        assert_eq!(def.view, View::Relation);
        assert!(def.arrows);
        assert_eq!(&*def.query, crate::fixtures::graph_query());
        assert_eq!(
            def.card
                .properties
                .iter()
                .map(|p| p.field.to_string())
                .collect::<Vec<_>>(),
            DEFAULT_CARD
        );
    }
}
