use super::*;
use lince_content::{
    harness::{StageDouble, headless_content},
    vocab::Lod,
};

#[test]
fn native_face_follows_theme_changes_in_place_with_strict_reference_types() {
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [800., 600.]);
    stage.w().add_item(
        1,
        "Square",
        Rc::new(|w, _, root| {
            w.node(root, NodeKind::Box, LayoutStyle::column(), Visual::NONE);
            let frame = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column().fixed(100., 100.),
                Visual::NONE,
            );
            w.part_key(frame, "square.face");
        }),
    );
    let mut edits = Edits::default();
    let edit = edits.parts.entry("face".into()).or_default();
    edit.token_uses.insert("background".into(), "Accent".into());
    edit.token_uses.insert("radius".into(), "Roundness".into());
    edit.token_uses.insert("padding".into(), "Padding".into());
    let item = square(edits.clone());
    decorate(stage.w(), 1, &item);
    stage.place(1, [0., 0.], [180., 180.], Lod::Live);
    stage.attach();
    stage.pump();
    let w = stage.w();
    let root = w.items[&1].root;
    let frame = nodes(w, root)["face"];
    let version = w.rows.ver[frame as usize];
    assert_eq!(part_id(w, 1, frame).as_deref(), Some("face"));
    let info = describe(w, 1);
    validate(&info, &edits).unwrap();
    for (usage, reference) in [
        ("background", "NotAToken"),
        ("background", "Padding"),
        ("background", "CanvasBackground"),
        ("text", "Ink"),
        ("padding", "Roundness"),
        ("radius", "Accent"),
        ("border", "SandBackground"),
    ] {
        let mut invalid = edits.clone();
        invalid
            .parts
            .get_mut("face")
            .unwrap()
            .token_uses
            .insert(usage.into(), reference.into());
        assert!(
            validate(&info, &invalid).is_err(),
            "{usage} accepted {reference}"
        );
    }
    for (key, value) in [
        ("border", TokenValue::Number(0.)),
        ("spacing", TokenValue::Color([0; 4])),
        ("width", TokenValue::Number(f32::INFINITY)),
        ("BackgroundColor", TokenValue::Color([0; 4])),
    ] {
        let mut invalid = edits.clone();
        invalid
            .parts
            .get_mut("face")
            .unwrap()
            .tokens
            .insert(key.into(), value);
        assert!(validate(&info, &invalid).is_err());
    }
    assert!(matches!(
        face_paint(w, 1, Token::SandBackground),
        Ok(FacePaint::Reference(Token::Accent))
    ));
    let fill = info
        .iter()
        .find(|part| part.id == "face")
        .unwrap()
        .tokens
        .iter()
        .find(|t| t.token == "background")
        .unwrap();
    assert_eq!(fill.source, "Theme · Accent");
    assert_eq!(fill.source_part.as_deref(), Some("face"));
    assert!(fill.authored.is_none());
    let themes = palette::themes(w);
    for (color, size) in [([35, 70, 80, 255], 5.), ([130, 90, 50, 255], 9.)] {
        let mut layer = palette::WorkspaceStyle::default();
        assert!(
            layer
                .definition
                .set(Token::Accent, palette::TokenValue::Color(color))
        );
        assert!(
            layer
                .definition
                .set(Token::Roundness, palette::TokenValue::Number(size))
        );
        assert!(
            layer
                .definition
                .set(Token::Padding, palette::TokenValue::Number(size))
        );
        assert!(themes.restore_item(
            w,
            1,
            palette::ItemStyle {
                workspace: Some(Rc::new(layer)),
                ..Default::default()
            }
        ));
        let i = frame as usize;
        let style = w.styles.v(w.rows.vstyle[i]);
        assert_eq!(style.fill.to_le_bytes(), color);
        assert_eq!(style.radius, size);
        assert_eq!(
            w.styles.layout[w.rows.lstyle[i].0 as usize].padding,
            [size; 4]
        );
        assert_eq!(w.rows.ver[i], version);
        assert_eq!(nodes(w, root)["face"], frame);
    }
    w.part_key(frame, "square.activate");
    assert_eq!(nodes(w, root)["face"], frame);
    let other = w.rows.children(root).find(|n| *n != frame).unwrap();
    w.part_key(other, "square.face");
    assert!(!nodes(w, root).contains_key("face"));
}

fn square(edits: Edits) -> NewItem {
    let square = api::Component::Authored {
        base: Box::new(api::Component::Native {
            kind: "square".into(),
            settings: Default::default(),
            bindings: vec![],
        }),
        edits,
    };
    NewItem {
        placement: crate::adding::new_placement(
            lince_scene::Content::Native {
                kind: crate::sands::SQUARE.into(),
            },
            [0.; 2],
            [180.; 2],
            "Square",
        ),
        area: None,
        settings: vec![(
            COMPONENT.into(),
            Value::Text(serde_json::to_string(&square).unwrap().into()),
        )],
    }
}

#[test]
fn square_shape_redraw_preserves_face_theme_and_native_button_behavior() {
    use lince_sands::sand::{SandDef, Store, sand};
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [800., 600.]);
    let store = Rc::new(Store::default());
    stage
        .w()
        .add_item(1, "Square", sand(store.clone(), SandDef::square()));
    let mut edits = Edits::default();
    edits
        .parts
        .entry("face".into())
        .or_default()
        .token_uses
        .insert("background".into(), "Accent".into());
    let item = square(edits);
    decorate(stage.w(), 1, &item);
    stage.place(1, [0.; 2], [180.; 2], Lod::Live);
    stage.attach();
    let mut previous = None;
    for (event, key, button) in [
        ("", "square.face", false),
        ("toggle", "square.activate", true),
        ("", "square.face", false),
    ] {
        assert!(store.change(stage.w(), 1, |d| d.event = event.into()));
        stage.pump();
        let w = stage.w();
        let root = w.items[&1].root;
        let node = mounted_nodes(w, 1, root)["face"];
        let generation = (node, w.rows.ver[node as usize]);
        assert_ne!(previous, Some(generation));
        previous = Some(generation);
        assert_eq!(w.rows.part_keys[&node].as_ref(), key);
        let visual = w.styles.v_src(w.rows.vstyle[node as usize]);
        assert_eq!(visual.fill, palette::token(Token::Accent));
        if button {
            assert!(
                w.rows
                    .handlers
                    .get(&node)
                    .is_some_and(|h| h.click.is_some())
            );
        }
        assert!(matches!(
            face_paint(w, 1, Token::SandBackground),
            Ok(FacePaint::Reference(Token::Accent))
        ));
    }
}
