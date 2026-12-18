//! A Cargo or ESP-IDF document is never the in-process assembler's (Ailuros 14): "Compile RV32I" on
//! it names why and sends the Program's `karma.firmware` "compile" question for its granted source.
//! An assembler source is not sent to the Program.

use lince_components::editor::DocStore;
use lince_content::bus::Request;
use lince_content::harness::{StageDouble, headless_content};
use lince_content::rows::Role;
use lince_content::text::face_from_bytes;
use lince_content::vocab::{FileGrant, FileMode, FileScope, Lod};
use lince_content::world::ShellEvent;
use lince_ide::{Ide, IdeDef};
use std::rc::Rc;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

fn setup() -> StageDouble {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato loads"));
    let (c, block) = headless_content(Arc::new(db)).expect("headless content");
    StageDouble::new(c, block, [1920.0, 1080.0])
}

/// The specs of the `karma.firmware` questions sent so far.
fn firmware_runs(d: &StageDouble) -> Vec<Arc<str>> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| match r {
            Request::Run { spec, .. } if spec.contains("karma.firmware") => Some(spec.clone()),
            _ => None,
        })
        .collect()
}

fn compile(name: &str, source: &str) -> Vec<Arc<str>> {
    let mut d = setup();
    let ide = Ide::install(d.w(), Rc::new(DocStore::default()));
    d.w()
        .add_item(1, "IDE Castle", ide.builder(IdeDef::default()));
    d.place(1, [0.0, 0.0], [1120.0, 800.0], Lod::Live);
    d.pump();
    d.attach();
    d.w().shell_event(&ShellEvent::FileGranted {
        item: 1,
        grants: vec![FileGrant {
            source: source.into(),
            name: name.into(),
            mode: FileMode::ReadWrite,
            scope: FileScope::File,
        }],
    });
    d.pump();
    d.click(Role::Button, "Compile RV32I").expect("the compile button");
    d.pump();
    firmware_runs(&d)
}

#[test]
fn a_cargo_document_is_built_by_the_program_and_never_assembled_here() {
    let source = "file:0123456789abcdef0123456789abcdef";
    let sent = compile("main.rs", source);
    assert_eq!(sent.len(), 1, "one Program build: {sent:?}");
    assert!(
        sent[0].contains("compile") && sent[0].contains(source) && sent[0].contains("main.rs"),
        "{}",
        sent[0]
    );
    assert_eq!(
        lince_ide::firmware::compile_form(source, "main.rs"),
        serde_json::json!({ "op": "compile", "source": source, "name": "main.rs" })
    );
    // An RV32I assembler source stays the in-process assembler's.
    let sent = compile("blink.s", "file:fedcba9876543210fedcba9876543210");
    assert!(sent.is_empty(), "{sent:?}");
}
