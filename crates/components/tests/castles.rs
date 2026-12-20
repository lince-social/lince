//! Custom Castles (CC12) through the stage double: the library lists what the Program answered,
//! asks the Program to add or delete a Castle, saves the selection under a name it checked, and
//! shows the Program's answer, posted from another thread.

use lince_components::castles::{CastleEntry, CastleOp, Castles, selection};
use std::rc::Rc;
use lince_components::{Components, Kind};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::text::face_from_bytes;
use lince_content::vocab::Lod;
use lince_wire::UiEvent;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

fn setup() -> (StageDouble, Components) {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    let components = Components::install(d.w());
    d.w()
        .add_item(1, "Castles", components.builder(Kind::Castles));
    d.place(1, [0.0, 0.0], [520.0, 400.0], Lod::Live);
    d.pump();
    d.attach();
    (d, components)
}

#[test]
fn the_library_lists_adds_deletes_and_saves_the_selection() {
    let (mut d, components) = setup();
    // Emulate the Program's review. A commit must name the same selection
    // and carry the preview digest before the Program receives the save.
    let library = components.castles.clone();
    d.w().set_ext(Rc::new(selection::Host(Rc::new(move |w, request| {
        const DIGEST: [u8; 32] = [7; 32];
        assert_eq!(request.items, [5, 6, 7]);
        if let Some((name, digest)) = request.commit {
            assert_eq!(digest, DIGEST);
            library.save(w, &name, request.items).unwrap();
        } else {
            w.set(request.reply, selection::State::Ready(selection::Preview {
                digest: DIGEST,
                summary: "Three selected items".into(),
            }));
        }
    }))));
    assert_eq!(
        components.castles.take_ops(),
        vec![CastleOp::Refresh],
        "the list is asked for once"
    );
    d.wait(
        lince_content::harness::Wait::Visible(Role::Label, "No custom Castles saved yet.".into()),
        4,
    )
    .ok();
    let poster = d.c.w.poster();
    std::thread::spawn(move || {
        Castles::post_list(
            &poster,
            vec![
                CastleEntry {
                    file: "room.castle".into(),
                    name: "Room".into(),
                    items: 12,
                    bytes: 48_000,
                },
                CastleEntry {
                    file: "desk.castle".into(),
                    name: "Desk".into(),
                    items: 3,
                    bytes: 2_000,
                },
            ],
        );
    })
    .join()
    .unwrap();
    d.pump();
    d.attach();
    d.click(Role::Button, "Add Room").expect("the Room's Add");
    d.click(Role::Button, "Delete Desk")
        .expect("the Desk's Delete");
    assert_eq!(
        components.castles.take_ops(),
        vec![
            CastleOp::Add {
                file: "room.castle".into()
            },
            CastleOp::Delete {
                file: "desk.castle".into()
            }
        ]
    );
    d.click(Role::Button, "Save selected group as a custom Castle")
        .expect("the save button");
    assert!(
        components.castles.take_ops().is_empty(),
        "no name, no selection: nothing asked"
    );
    d.send(UiEvent::Selection {
        items: vec![5, 6, 7],
        windows: vec![],
    });
    d.pump();
    d.click(Role::TextInput, "Custom Castle name")
        .expect("the name field");
    d.text("Study");
    d.pump();
    d.click(Role::Button, "Save selected group as a custom Castle")
        .expect("the save button");
    assert_eq!(
        components.castles.take_ops(),
        vec![CastleOp::Save {
            name: "Study".into(),
            items: vec![5, 6, 7]
        }]
    );
    let poster = d.c.w.poster();
    std::thread::spawn(move || Castles::post_done(&poster, Ok(Arc::from("Saved “Study”"))))
        .join()
        .unwrap();
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Label, "Saved “Study”").is_some()
            || d.c.w.peek(components.castles.status).flatten().as_deref() == Some("Saved “Study”")
    );
}
