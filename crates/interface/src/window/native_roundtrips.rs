use super::*;
use crate::canvas_host::layout as projection;
use lince_scene::PlacementFlags as Flags;
use lince_stage::shell::moves::{Moved, MovedPlacement, PortalLanding, WorkspaceMove};

struct Canvas {
    scene: Scene,
    view: View,
    state: api::State,
}

impl Canvas {
    fn new(scene: Scene, view: View) -> Self {
        let index = snapshot::Index::new(&scene).unwrap();
        let before = snapshot::capture(&scene, &index, &view).unwrap();
        let state = api::State::new(before, factories::registry()).unwrap();
        Self { scene, view, state }
    }

    fn gesture(&mut self, edit: LayoutEdit) -> Result<api::Receipt, String> {
        let index = snapshot::Index::new(&self.scene)?;
        let mut operations = layout(&self.scene, &index, &self.state.snapshot, &edit)?;
        let mutation = if operations.len() == 1 {
            operations.pop().unwrap()
        } else {
            Mutation::Batch {
                mutations: operations,
            }
        };
        self.apply(mutation)
    }

    fn apply(&mut self, mutation: Mutation) -> Result<api::Receipt, String> {
        let mut index = snapshot::Index::new(&self.scene)?;
        let mut state = self.state.clone();
        let before = state.snapshot.clone();
        let request = Request::Mutate {
            request_id: nucleus::new_uid("request"),
            expected_revision: before.revision,
            mutation: mutation.clone(),
        };
        request.validate()?;
        let Response::Receipt { receipt } = state.handle(&request)? else {
            unreachable!()
        };
        let mut changes = apply::plan(&self.scene, &mut index, &before, &state.snapshot)?;
        projection::plan(
            &self.scene,
            &index,
            &before,
            &state.snapshot,
            (&mutation, &receipt),
            true,
            &mut changes,
        )?;
        let mut scene = self.scene.clone();
        for op in changes.ops {
            scene.apply(&op).map_err(|e| e.to_string())?;
        }
        let index = snapshot::Index::new(&scene)?;
        state.normalize_applied_snapshot(snapshot::capture(&scene, &index, &self.view)?)?;
        self.state = state;
        self.scene = scene;
        Ok(receipt)
    }
}

#[test]
fn repeated_zoomed_drags_compare_the_saved_origin_and_reject_stale_moves() {
    let (mut scene, view, workspace, pid) = setup("todo");
    scene.placements.get_mut(&pid).unwrap().content = Content::Program {
        app_id: "com.mitchellh.ghostty".into(),
        command: None,
    };
    let mut host = Canvas::new(scene, view);
    let zoom = (1.0 / lince_wire::screen::ZOOM_STEP).powi(2);
    let first = [-142.0 / zoom, -76.0 / zoom];
    let second = [-181.0 / zoom, -131.0 / zoom];
    let moved = |start, position| LayoutEdit::Boxes(vec![BoxEdit {
        pid,
        workspace,
        row: 1,
        record: None,
        start,
        position,
        resize: None,
        pin: None,
        dynamic: false,
    }]);
    host.gesture(moved([0.; 2], first)).unwrap();
    let saved = host.scene.placements[&pid].pos;
    assert_ne!(saved.to_units()[..2], first);
    let receipt = host.gesture(moved(first, second)).unwrap();
    assert_eq!(host.scene.placements[&pid].pos, WorldPos::from_units([second[0], second[1], 0.]));
    assert!(host.gesture(moved(first, [1., 1.])).is_err());
    host.apply(Mutation::UndoChanges { receipt: receipt.request_id }).unwrap();
    assert_eq!(host.scene.placements[&pid].pos, saved);
}

#[test]
fn transfer_checks_source_and_preserves_stack_and_position_through_undo() {
    let (mut scene, view, from, pid) = setup("todo");
    let (other, to) = (Pid::generate(), Pid::generate());
    scene.apply(&placement_op(from, other, "todo")).unwrap();
    scene
        .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(to, "Destination", 1),
            settings: Vec::new(),
        })))
        .unwrap();
    let mut host = Canvas::new(scene, view);
    let position = WorldPos::from_units([103., -24., 5.]);
    let edit = LayoutEdit::Transfer {
        source: vec![(pid, from)],
        movement: Box::new(WorkspaceMove {
            command: 0,
            to: 1,
            to_pid: Some(to),
            placements: vec![MovedPlacement {
                what: Moved::Item(1),
                pid: Some(pid),
            }],
            landing: Some(PortalLanding { from: 0, position }),
        }),
    };
    let receipt = host.gesture(edit.clone()).unwrap();
    assert_eq!(receipt.affected_count, 1);
    assert_eq!(host.scene.placements[&pid].workspace, to);
    assert_eq!(host.scene.placements[&pid].pos, position);
    assert_eq!(host.scene.workspaces[&from].z_order.as_slice(), &[other]);
    assert!(host.gesture(edit).is_err());
    host.apply(Mutation::UndoChanges {
        receipt: receipt.request_id,
    })
    .unwrap();
    assert_eq!(host.scene.placements[&pid].workspace, from);
    assert_eq!(host.scene.placements[&pid].pos, WorldPos::ORIGIN);
    assert_eq!(
        host.scene.workspaces[&from].z_order.as_slice(),
        &[pid, other]
    );
}

#[test]
fn multi_item_stack_undo_restores_order_and_detects_conflicts() {
    let (mut scene, view, ws, a) = setup("todo");
    let [b, c, d] = std::array::from_fn(|_| Pid::generate());
    for id in [b, c, d] {
        scene.apply(&placement_op(ws, id, "todo")).unwrap();
    }
    let mut host = Canvas::new(scene, view);
    let edit = LayoutEdit::Stack(vec![(c, ws, ZAt::Bottom), (d, ws, ZAt::Above(c))]);
    let receipt = host.gesture(edit.clone()).unwrap();
    assert_eq!(receipt.affected_count, 2);
    assert_eq!(host.scene.workspaces[&ws].z_order.as_slice(), &[c, d, a, b]);
    host.apply(Mutation::UndoChanges {
        receipt: receipt.request_id,
    })
    .unwrap();
    assert_eq!(host.scene.workspaces[&ws].z_order.as_slice(), &[a, b, c, d]);
    let receipt = host.gesture(edit).unwrap();
    host.gesture(LayoutEdit::Stack(vec![(b, ws, ZAt::Bottom)]))
        .unwrap();
    assert!(
        host.apply(Mutation::UndoChanges {
            receipt: receipt.request_id
        })
        .is_err()
    );
    assert_eq!(host.scene.workspaces[&ws].z_order.as_slice(), &[b, c, d, a]);
}

#[test]
fn presentation_flags_preserve_private_bits_and_fail_closed_on_stale_or_generated_controls() {
    let (mut scene, view, ws, pid) = setup("todo");
    let private = Flags(Flags::CAPTURE_OK | Flags::NON_INTERACTIVE | Flags::PHYSICS);
    scene.placements.get_mut(&pid).unwrap().flags = private;
    let mut host = Canvas::new(scene, view);
    let shown = private.with(Flags::FLOATING | Flags::WORLD_PINNED, true);
    let gesture = LayoutEdit::Flags(vec![(pid, private, shown)]);
    let receipt = host.gesture(gesture.clone()).unwrap();
    assert_eq!(host.scene.placements[&pid].flags, shown);
    let metadata = &host.state.snapshot.placements[0].metadata;
    assert_eq!(
        metadata.layout_flags,
        BTreeSet::from([api::LayoutFlag::Floating])
    );
    assert!(metadata.spatial.world_pinned);
    for name in ["capture_ok", "non_interactive", "physics"] {
        assert!(serde_json::from_value::<api::LayoutFlag>(serde_json::json!(name)).is_err());
    }
    assert!(host.gesture(gesture).is_err());
    assert!(
        host.gesture(LayoutEdit::Flags(vec![(
            pid,
            shown,
            shown.with(Flags::CAPTURE_OK, false)
        )]))
        .is_err()
    );
    host.apply(Mutation::Undo {
        receipt: receipt.request_id,
    })
    .unwrap();
    assert_eq!(host.scene.placements[&pid].flags, private);
    host.scene.placements.get_mut(&pid).unwrap().content = Content::Member {
        owner: Pid::generate(),
        key: 0,
        record: nucleus::new_uid("r").into(),
    };
    assert!(
        host.gesture(LayoutEdit::Flags(vec![(pid, private, shown)]))
            .is_err()
    );
    assert!(
        host.gesture(LayoutEdit::Stack(vec![(pid, ws, ZAt::Bottom)]))
            .is_err()
    );
}
