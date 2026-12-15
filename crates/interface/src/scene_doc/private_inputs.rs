//! Private inputs for the mounted document checks. Only the folder chooser
//! and the external Stage snapshot are supplied here. The real UI queue,
//! session, journal worker and completion callback are exercised unchanged.
use super::*;
use lince_scene::{Content, Placement, Room, RoomMember, RoomRole, WorldPos};

#[derive(Default)]
pub(crate) struct Inputs {
    folder: RefCell<Option<Folder>>,
    ids: RefCell<Option<(Pid, Pid)>>,
    outcome: RefCell<Option<Result<String, String>>>,
}
impl Inputs {
    pub(crate) fn mount(w: &mut World) -> Rc<Self> {
        let input = Rc::new(Self::default());
        w.set_ext(input.clone());
        input
    }
    pub(crate) fn offer(&self, path: PathBuf) {
        std::fs::create_dir_all(&path).unwrap();
        let name = path.file_name().unwrap().to_str().unwrap().into();
        assert!(self.folder.replace(Some(Folder { path, name })).is_none());
    }
    pub(crate) fn take(&self) -> Option<Result<String, String>> {
        self.outcome.take()
    }
}

pub(super) fn chosen(w: &World) -> Option<Folder> {
    w.ext::<Inputs>()?.folder.take()
}
pub(super) fn finished(w: &World, outcome: &Outcome) {
    if let Some(test) = w.ext::<Inputs>() {
        assert!(test.outcome.replace(outcome.said.clone()).is_none());
    }
}
pub(super) fn canvas(w: &World, ws: Pid) -> Option<Gathered> {
    let test = w.ext::<Inputs>()?;
    let (room, item) = *test
        .ids
        .borrow_mut()
        .get_or_insert_with(|| (Pid::generate(), Pid::generate()));
    let mut scene = bridge::Rows::default();
    scene.rooms.insert(
        room,
        Room {
            pid: room,
            workspace: ws,
            name: crate::driver::showoff::ROOM.into(),
            home: WorldPos::from_units([0.; 3]),
            home_orient: lince_scene::IDENTITY,
            ambient: [1.; 4],
            parent: None,
        },
    );
    let mut placement = Placement::new(
        item,
        ws,
        Content::Native {
            kind: crate::sands::SQUARE.into(),
        },
        WorldPos::from_units([150., 120., 25.]),
        [100., 100.],
    );
    placement.summary.title = crate::driver::showoff::BRACKET_TITLE.into();
    placement.room = Some(RoomMember {
        room,
        role: RoomRole::Content,
    });
    scene.placements.insert(item, placement);
    let (sender, rows) = mpsc::channel();
    sender.send(scene).unwrap();
    Some(Gathered {
        active: Some(ws),
        selected: vec![Some(item)],
        scene: Some(rows),
        attached: vec![],
        copies: Some(0),
    })
}
