//! The IDE's old find row and embedded File Explorer, through the stage double.

use lince_components::editor::DocStore;
use lince_content::harness::{headless_content, StageDouble, Wait};
use lince_content::rows::Role;
use lince_content::text::face_from_bytes;
use lince_content::vocab::Lod;
use lince_tools_ide::{Ide, IdeDef};
use std::rc::Rc;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"));

fn setup() -> StageDouble {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato loads"));
    let (c, block) = headless_content(Arc::new(db)).expect("headless content");
    StageDouble::new(c, block, [1920.0, 1080.0])
}

#[test]
fn find_shows_the_old_row_and_the_explorer_sits_beside_the_text() {
    let mut d = setup();
    let ide = Ide::install(d.w(), Rc::new(DocStore::default()));
    d.w().add_item(1, "IDE Castle", ide.builder(IdeDef::default()));
    d.place(1, [0.0, 0.0], [1120.0, 800.0], Lod::Live);
    d.pump();
    d.attach();
    // The embedded explorer's own controls.
    assert!(d.find(Role::Button, "Open folder").is_some());
    assert!(d.find(Role::TextInput, "Find text").is_none());
    d.click(Role::Button, "Find").unwrap();
    d.wait(Wait::Visible(Role::TextInput, "Find text".into()), 3).unwrap();
    for name in ["Find next", "Previous", "Replace", "Replace all", "Go"] {
        assert!(d.find(Role::Button, name).is_some(), "{name}");
    }
    // "Find" again hides it.
    d.click(Role::Button, "Find").unwrap();
    d.pump();
    assert!(d.find(Role::TextInput, "Find text").is_none());
}
