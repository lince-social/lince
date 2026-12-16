//! Exercise the mounted Item controls. The command must follow the same
//! selection as the tab, even when two items have identical visible names.
use super::*;
use lince_content::vocab::{Lod, Placed};
use lince_workspace::item::{self, ItemControls, controls};

#[test]
fn behavior_editor_follows_the_selected_occurrence_and_refuses_an_empty_selection() {
    let dir = tempfile::tempdir().unwrap();
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [360., 640.]);
    install_store(stage.w(), dir.path());
    let t = stage.w().ext::<ItemControls>().unwrap();
    let model = workspace::model(stage.w()).unwrap();
    assert!(controls::open_behavior(stage.w()).is_err());
    let first = Pid::generate();
    let second = Pid::generate();
    for (id, pid) in [(7, first), (8, second)] {
        stage.w().add_item(id, "Chair", Rc::new(|_, _, _| {}));
        crate::areas::placed(stage.w(), id, pid);
        stage.place(id, [0., 0.], [48., 60.], Lod::Live);
    }
    stage.attach();
    stage.pump();
    for (id, pid) in [(7, first), (8, second)] {
        let w = stage.w();
        w.set(model.edit, true);
        w.set(model.selection, vec![id]);
        item::sync(w, &t);
        assert_eq!(t.subject(w), Some(Placed::Item(id)));
        w.set(t.controls.minimized, true);
        controls::open_behavior(w).unwrap();
        assert_eq!(w.peek(t.controls.page), Some(controls::Page::Behavior));
        assert_eq!(w.peek(t.controls.minimized), Some(false));
        let panel = t.controls.item.get().unwrap();
        stage.place(panel, [48., 12.], [300., 576.], Lod::Live);
        stage.pump();
        let w = stage.w();
        for title in [
            "Observe",
            "Behaviors on this item",
            "Attach rule or model",
            "Teach",
            "Find a solution",
        ] {
            assert!(
                w.rows
                    .semantics
                    .iter()
                    .any(|(&n, s)| w.rows.is_live(n) && s.name.as_deref() == Some(title)),
                "missing selection shortcut {title}"
            );
        }
        let drafts: Vec<_> = w
            .rows
            .semantics
            .iter()
            .filter_map(|(&n, s)| {
                if !w.rows.is_live(n) || s.name.as_deref() != Some("Behavior draft") {
                    return None;
                }
                w.field_text(n)
                    .map(|s| serde_json::from_str::<Value>(s).unwrap())
            })
            .collect();
        assert_eq!(drafts.len(), 1);
        let selected = &drafts[0]["reads"]["selection"];
        assert_eq!(selected["subject"], pid.ulid());
        assert_eq!(selected["member"], "item");
        assert_eq!(selected["owner"], "desktop");
        assert_eq!(drafts[0]["actions"], json!([]));
    }
    let w = stage.w();
    w.set(model.selection, Vec::new());
    item::sync(w, &t);
    assert!(controls::open_behavior(w).is_err());
    assert!(!t.controls.is_shown());
}
