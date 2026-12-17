//! The default elements of a workspace (`05u` #38): the corner mark, the toolbar it reveals, the
//! edit panel, the palette, the deletion dialog, the tooltip, the tutorial's card and Overview, as
//! `lince_workspace::Workspace::defaults` lists them. They are ordinary placements of the
//! saved scene (J-23: a pin, a fill flag, a visibility rule, a layer), seeded into a workspace once
//! (P-31), so the user moves, restyles and removes them like any element and the change is saved.
//!
//! The Program restores them on the Stage's thread before its first frame — placed, pinned or
//! filling, layered, shown by their rule, with their persistent ids so that the Stage saves their
//! moves ([`place`]) — and declares their builders in Content ([`declare`]).

use lince_content::vocab::{CoverRect, ScreenPin, Visible};
use lince_content::world::World;
use lince_scene::{
    Content, NewPlacement, Pid, Pin, Placement, PlacementFlags, PlacementValue, Scene, SceneOp,
    Summary, Text, Value, Visibility, WorldPos, ZAt,
};
use lince_stage::host::Host;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::Stage;
use lince_wire::ItemId;
use lince_workspace::model::Op;
use lince_workspace::{Kind, Placement as Place, Show, Workspace};
use std::rc::Rc;

/// The workspace setting that says its defaults were seeded: they are seeded once, so a default
/// the user removed stays removed (P-31).
pub const SEEDED: &str = "elements.seeded";

/// The natural size a filling element takes if the user lets it stop filling.
const FILL_NATURAL: [f32; 2] = [640.0, 480.0];
/// The tooltip's natural size until it is shown (it is sized each time).
const POPUP_NATURAL: [f32; 2] = [240.0, 40.0];

/// Every kind of the workspace components, with the name the saved scene gives it (`Content::Native`).
const KINDS: [(Kind, &str); 8] = [
    (Kind::CornerMark, "workspace.corner-mark"),
    (Kind::Toolbar, "workspace.toolbar"),
    (Kind::EditPanel, "workspace.edit-panel"),
    (Kind::Palette, "workspace.palette"),
    (Kind::DeleteDialog, "workspace.delete-dialog"),
    (Kind::Tooltip, "workspace.tooltip"),
    (Kind::Tutorial, "workspace.tutorial"),
    (Kind::Overview { monitor: None }, "workspace.overview"),
];

/// The saved scene's name of a kind of the workspace components.
pub fn kind_name(kind: Kind) -> &'static str {
    let kind = match kind {
        Kind::Overview { .. } => Kind::Overview { monitor: None },
        k => k,
    };
    KINDS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or("workspace.unknown", |(_, n)| n)
}

/// The kind of the workspace components a saved native kind names, if it is one.
pub fn kind_of(name: &str) -> Option<Kind> {
    KINDS.iter().find(|(_, n)| *n == name).map(|(k, _)| *k)
}

fn scene_pin(p: ScreenPin) -> Pin {
    Pin {
        anchor: p.anchor,
        offset: p.offset,
        scale: p.scale,
    }
}

fn screen_pin(p: Pin) -> ScreenPin {
    ScreenPin {
        anchor: p.anchor,
        offset: p.offset,
        scale: p.scale,
    }
}

/// Updates the saved geometry of the toolbar and bell where it still matches an old default.
pub(crate) fn upgrade_corner_controls(scene: &Scene) -> Vec<SceneOp> {
    use lince_workspace::toolbar::{CONTROL_H, GAP, PAD, SIZE};

    // The default toolbar width and bell x-offset were saved together when a workspace was seeded.
    const OLD_DEFAULTS: [(f32, f32); 3] = [(760.0, 746.0), (505.0, 507.0), (551.0, 553.0)];
    let toolbar_kind = kind_name(Kind::Toolbar);
    let bell_pin = crate::boards::bell_pin();
    let mut ops = Vec::new();
    for workspace in scene.workspaces_in_order() {
        let Some(bell) = crate::boards::bell_pid(scene, workspace.pid)
            .and_then(|pid| scene.placements.get(&pid))
        else {
            continue;
        };
        let Some(toolbar) = workspace
            .z_order
            .iter()
            .filter_map(|pid| scene.placements.get(pid))
            .find(|p| matches!(&p.content, Content::Native { kind } if &**kind == toolbar_kind))
        else {
            continue;
        };
        let Some(pin) = toolbar.pin else { continue };
        if toolbar.flags != PlacementFlags::default()
            || bell.natural != crate::boards::BELL_SIZE
            || bell.flags != PlacementFlags::default()
        {
            continue;
        }
        // The two elements may have been seeded in different releases.
        let default_width = toolbar.natural == SIZE
            || OLD_DEFAULTS
                .iter()
                .any(|&(width, _)| toolbar.natural == [width, SIZE[1]]);
        let default_bell = bell.pin == Some(bell_pin)
            || OLD_DEFAULTS.iter().any(|&(_, x)| {
                bell.pin
                    == Some(Pin {
                        offset: [x, bell_pin.offset[1]],
                        ..bell_pin
                    })
            });
        if !default_width || !default_bell {
            continue;
        }
        if toolbar.natural != SIZE {
            ops.push(SceneOp::SetPlacement {
                pid: toolbar.pid,
                value: PlacementValue::Natural(SIZE),
            });
        }
        // Keep the button on the inside of the screen, accounting for the
        // badge space to its right. A dragged left pin retains its anchor.
        let before = pin.anchor[0] > 0.5 || pin.offset[0] >= (CONTROL_H + GAP) * pin.scale;
        let x = if before {
            PAD - GAP - CONTROL_H
        } else {
            SIZE[0] - PAD + GAP
        };
        let mut adjacent = pin;
        adjacent.offset[0] += (x - pin.anchor[0] * (SIZE[0] - bell.natural[0])) * pin.scale;
        adjacent.offset[1] -= PAD * pin.scale;
        if bell.pin != Some(adjacent) {
            ops.push(SceneOp::SetPlacement {
                pid: bell.pid,
                value: PlacementValue::Pin(Some(adjacent)),
            });
        }
    }
    ops
}

/// The ops that give `workspace` its default elements, or `None` when it has had them (or does
/// not exist). One batch: the placements in `Workspace::defaults`' order (a trigger before the
/// element it reveals), each on top of the stacking order, then the setting that marks the
/// workspace seeded. A filling element is pinned at the top-left as well, so that it stays on the
/// screen at its natural size if the user lets it stop filling.
pub fn seed(scene: &Scene, workspace: Pid) -> Option<Vec<SceneOp>> {
    if !scene.workspaces.contains_key(&workspace)
        || scene
            .settings
            .contains_key(&(workspace, Text::from(SEEDED)))
    {
        return None;
    }
    Some(seed_ops_with(workspace, |t| {
        !scene
            .settings
            .contains_key(&(workspace, Text::from(t.seeded)))
    }))
}

/// The ops of [`seed`] for `workspace`, unchecked: for a workspace being created, which the saved
/// scene does not hold yet (they follow its `AddWorkspace` in the same batch). The component crates'
/// default elements come with them (the boards' notification elements, P-69).
pub fn seed_ops(workspace: Pid) -> Vec<SceneOp> {
    seed_ops_with(workspace, |_| true)
}

/// [`seed_ops`], with the default elements of each component crate `component` takes.
fn seed_ops_with(
    workspace: Pid,
    component: impl Fn(&crate::store::ComponentKinds) -> bool,
) -> Vec<SceneOp> {
    let defaults = Workspace::defaults();
    let pids: Vec<Pid> = defaults.iter().map(|_| Pid::generate()).collect();
    let pid_of = |kind: Kind| {
        defaults
            .iter()
            .position(|d| d.kind == kind)
            .map(|i| pids[i])
    };
    let mut ops = Vec::with_capacity(defaults.len() + 1);
    for (d, &pid) in defaults.iter().zip(&pids) {
        let top_left = Some(scene_pin(ScreenPin::at([0.0, 0.0])));
        let (pin, flags, natural) = match d.placement {
            Place::Pin { pin, size } => (Some(scene_pin(pin)), PlacementFlags::default(), size),
            Place::Fill(CoverRect::Usable) => (
                top_left,
                PlacementFlags::default().with(PlacementFlags::MAXIMISED, true),
                FILL_NATURAL,
            ),
            Place::Fill(CoverRect::Output) => (
                top_left,
                PlacementFlags::default().with(PlacementFlags::FULLSCREEN, true),
                FILL_NATURAL,
            ),
            Place::Popup => (None, PlacementFlags::default(), POPUP_NATURAL),
        };
        let visibility = match d.show {
            Show::Always => Visibility::Always,
            Show::EditMode => Visibility::EditMode,
            Show::OnRequest => Visibility::OnDemand,
            Show::RevealedBy(kind, hide_ms) => pid_of(kind).map_or(Visibility::Always, |trigger| {
                Visibility::Reveal { trigger, hide_ms }
            }),
        };
        let mut p = Placement::new(
            pid,
            workspace,
            Content::Native {
                kind: Text::from(kind_name(d.kind)),
            },
            WorldPos::ORIGIN,
            natural,
        );
        p.pin = pin;
        p.flags = flags;
        p.visibility = visibility;
        p.layer = d.layer;
        p.summary = Summary {
            title: Text::from(d.title),
            colour: 0,
            accent: 0,
            icon: 0,
        };
        ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: p,
            at: ZAt::Top,
            area: None,
            settings: Vec::new(),
        })));
    }
    ops.push(SceneOp::Setting {
        pid: workspace,
        key: Text::from(SEEDED),
        value: Some(Value::Bool(true)),
    });
    for t in crate::store::COMPONENTS.iter().filter(|t| component(t)) {
        ops.extend((t.seed_ops)(workspace, pid_of(Kind::CornerMark)));
    }
    ops
}

/// An element of the workspace components as the saved scene holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub pid: Pid,
    pub kind: Kind,
    pub title: String,
    pub natural: [f32; 2],
    pub pin: Option<ScreenPin>,
    /// Its placement's whole flags: maximised or fullscreen for a filling element (stage DS-86).
    pub flags: PlacementFlags,
    pub layer: u8,
    pub visibility: Visibility,
}

/// The elements of the workspace components saved in `workspace`, bottom to top of its stacking order.
pub fn saved(scene: &Scene, workspace: Pid) -> Vec<Saved> {
    let Some(ws) = scene.workspaces.get(&workspace) else {
        return Vec::new();
    };
    ws.z_order
        .iter()
        .filter_map(|pid| scene.placements.get(pid))
        .filter_map(|p| {
            let Content::Native { kind } = &p.content else {
                return None;
            };
            let kind = kind_of(kind)?;
            Some(Saved {
                pid: p.pid,
                kind,
                title: p.summary.title.to_string(),
                natural: p.natural,
                pin: p.pin.map(screen_pin),
                flags: p.flags,
                layer: p.layer,
                visibility: p.visibility,
            })
        })
        .collect()
}

/// What the Stage made of a saved element: its item, for Content's declaration.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub item: ItemId,
    pub pid: Pid,
    pub kind: Kind,
    pub title: String,
}

/// Places the saved elements on the Stage's thread, before its first frame: each an item of
/// canvas workspace `workspace` with its persistent id (the Stage saves its moves, J-21), pinned
/// to the screen or filling it, in its layer, shown by its rule; an element revealed by a trigger
/// that is not among them is shown always. The tooltip stays hidden on the canvas until a control
/// shows it.
pub fn place<H: Host>(stage: &mut Stage<H>, workspace: u8, saved: &[Saved]) -> Vec<Placed> {
    let mut placed: Vec<(ItemId, &Saved)> = Vec::with_capacity(saved.len());
    for s in saved {
        let half = [s.natural[0] / 2.0, s.natural[1] / 2.0, 0.0];
        if let Some(item) = stage.add_item(
            workspace,
            Pose::flat(0.0, 0.0),
            half,
            0,
            Authority::Authored,
        ) {
            stage.set_item_pid(item, s.pid);
            placed.push((item, s));
        }
    }
    for &(item, s) in &placed {
        if let Some(pin) = s.pin {
            stage.set_item_pin(item, Some(pin));
        }
        stage.set_item_flags(item, s.flags);
        stage.set_layer(item, s.layer);
        match s.visibility {
            Visibility::Always => stage.set_visible(item, Visible::Always),
            Visibility::EditMode => stage.set_visible(item, Visible::EditMode),
            Visibility::OnDemand => stage.set_visible(item, Visible::Shown(false)),
            Visibility::Reveal { trigger, hide_ms } => {
                match placed.iter().find(|(_, t)| t.pid == trigger) {
                    Some(&(t, _)) => stage.set_reveal(item, t, hide_ms),
                    None => stage.set_visible(item, Visible::Always),
                }
            }
        }
    }
    placed
        .into_iter()
        .map(|(item, s)| Placed {
            item,
            pid: s.pid,
            kind: s.kind,
            title: s.title.clone(),
        })
        .collect()
}

/// Installs the workspace components in Content and gives each placed element its builder (built as
/// soon as it shows); `workspace` is the Stage workspace of the canvas they belong to (the
/// toolbar's percentage follows its zoom).
pub fn declare(w: &mut World, placed: &[Placed], workspace: u8) -> Workspace {
    let env = lince_workspace::Env {
        folders: Some(std::sync::Arc::new(crate::folders::LocalFolders)),
        ..lince_workspace::Env::default()
    };
    let components = Workspace::install(w, env);
    for p in placed {
        components.declare(w, p.item, p.kind, &p.title, workspace);
    }
    components
}

/// Carries out what the workspace components hand the Program, at the end of each Content turn in which
/// something ran (`World::on_turn_end`; never at rest): the deletion dialog's confirmed removal and
/// a single item's removal become `World::remove` — Content frees the rows, the Stage hides the
/// placements for good and saves the removal itself, one undo group (its DS-36) — after
/// `closing` has let go of what the removed items held (a terminal's session). An item from the
/// store is added at the centre of the view (P-36). The other operations (workspaces, settings,
/// bindings, commands) go to `rest` (the workspace model's side, P-41).
pub fn carry_out(
    w: &mut World,
    components: &Workspace,
    closing: Rc<dyn Fn(&[ItemId])>,
    rest: Option<Rc<dyn Fn(&mut World, Op)>>,
) {
    let model = components.model();
    w.on_turn_end(Rc::new(move |w: &mut World| {
        for op in model.take_ops() {
            let items = match op {
                Op::DeleteItems(items) => items,
                Op::RemoveItem(item) => vec![item],
                Op::AddItem { kind } => {
                    crate::store::add_item(w, &kind);
                    continue;
                }
                Op::OpenGallery => {
                    crate::gallery::open(w);
                    continue;
                }
                op => {
                    if let Some(rest) = &rest {
                        rest(w, op);
                    }
                    continue;
                }
            };
            closing(&items);
            w.remove(&items);
            crate::store::forget(w, &items);
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::{NewWorkspace, Workspace as SavedWorkspace};

    fn scene_with_workspace() -> (Scene, Pid) {
        let mut s = Scene::new();
        let ws = Pid::generate();
        s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: SavedWorkspace::new(ws, "Graph", 0),
            settings: Vec::new(),
        })))
        .expect("a workspace");
        (s, ws)
    }

    fn apply(s: &mut Scene, ops: &[SceneOp]) {
        for op in ops {
            s.apply(op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
        }
    }

    #[test]
    fn kind_names_round_trip() {
        for (kind, name) in KINDS {
            assert_eq!(kind_name(kind), name);
            assert_eq!(kind_of(name), Some(kind));
        }
        assert_eq!(
            kind_name(Kind::Overview { monitor: Some(2) }),
            "workspace.overview"
        );
        assert_eq!(kind_of("todo"), None);
    }

    #[test]
    fn a_workspace_is_seeded_once_with_every_default_as_an_ordinary_placement() {
        let (mut s, ws) = scene_with_workspace();
        let ops = seed(&s, ws).expect("a new workspace is seeded");
        apply(&mut s, &ops);
        s.check().expect("consistent");
        let defaults = Workspace::defaults();
        let saved = saved(&s, ws);
        assert_eq!(saved.len(), defaults.len());
        for (d, e) in defaults.iter().zip(&saved) {
            assert_eq!(
                (d.kind, d.title, d.layer),
                (e.kind, e.title.as_str(), e.layer),
                "in the defaults' order"
            );
        }
        let corner = &saved[0];
        assert_eq!(corner.kind, Kind::CornerMark);
        assert_eq!(corner.pin, Some(lince_workspace::BOTTOM_LEFT));
        assert!(
            !corner.flags.has(PlacementFlags::MAXIMISED)
                && !corner.flags.has(PlacementFlags::FULLSCREEN)
        );
        assert_eq!(corner.visibility, Visibility::Always);
        let bar = saved
            .iter()
            .find(|e| e.kind == Kind::Toolbar)
            .expect("the toolbar");
        assert_eq!(
            bar.visibility,
            Visibility::Reveal {
                trigger: corner.pid,
                hide_ms: 1000
            }
        );
        assert_eq!(bar.natural, lince_workspace::toolbar::SIZE);
        let panel = saved
            .iter()
            .find(|e| e.kind == Kind::EditPanel)
            .expect("the panel");
        assert_eq!(
            (panel.flags.has(PlacementFlags::MAXIMISED), panel.visibility),
            (true, Visibility::EditMode)
        );
        let dialog = saved
            .iter()
            .find(|e| e.kind == Kind::DeleteDialog)
            .expect("the dialog");
        assert_eq!(
            (
                dialog.flags.has(PlacementFlags::FULLSCREEN),
                dialog.visibility
            ),
            (true, Visibility::OnDemand)
        );
        let tip = saved
            .iter()
            .find(|e| e.kind == Kind::Tooltip)
            .expect("the tooltip");
        assert_eq!((tip.pin, tip.flags), (None, PlacementFlags::default()));
        assert_eq!(seed(&s, ws), None);
        apply(&mut s, &[SceneOp::RemovePlacement(bar.pid)]);
        assert_eq!(seed(&s, ws), None);
        assert_eq!(
            saved_kinds(&s, ws)
                .iter()
                .filter(|k| **k == Kind::Toolbar)
                .count(),
            0
        );
        assert!(
            s.apply(&SceneOp::RemovePlacement(corner.pid)).is_err(),
            "a trigger in use stays"
        );
        let revealed: Vec<Pid> = s.revealed_by(corner.pid).map(|p| p.pid).collect();
        for pid in revealed {
            apply(&mut s, &[SceneOp::RemovePlacement(pid)]);
        }
        apply(&mut s, &[SceneOp::RemovePlacement(corner.pid)]);
        s.check().expect("consistent");
        assert_eq!(seed(&s, Pid::generate()), None, "no workspace, no seed");
    }

    fn saved_kinds(s: &Scene, ws: Pid) -> Vec<Kind> {
        saved(s, ws).into_iter().map(|e| e.kind).collect()
    }

    #[test]
    fn a_trigger_cannot_go_while_it_reveals_an_element() {
        let (mut s, ws) = scene_with_workspace();
        let ops = seed(&s, ws).expect("seeded");
        apply(&mut s, &ops);
        let corner = saved(&s, ws)[0].pid;
        assert!(
            s.apply(&SceneOp::RemovePlacement(corner)).is_err(),
            "the toolbar still names it"
        );
    }

    #[test]
    fn a_moved_pin_and_a_restyle_are_what_is_restored() {
        let (mut s, ws) = scene_with_workspace();
        let ops = seed(&s, ws).expect("seeded");
        apply(&mut s, &ops);
        let corner = saved(&s, ws)[0].pid;
        let moved = Pin {
            anchor: [0.0, 1.0],
            offset: [240.0, -160.0],
            scale: 1.0,
        };
        apply(
            &mut s,
            &[
                SceneOp::SetPlacement {
                    pid: corner,
                    value: lince_scene::PlacementValue::Pin(Some(moved)),
                },
                SceneOp::SetPlacement {
                    pid: corner,
                    value: lince_scene::PlacementValue::Layer(3),
                },
            ],
        );
        let e = &saved(&s, ws)[0];
        assert_eq!(e.pin, Some(screen_pin(moved)));
        assert_eq!(e.layer, 3);
    }

    #[test]
    fn old_corner_controls_upgrade_without_moving_customized_placements() {
        use lince_workspace::toolbar::SIZE;

        let (mut scene, ws) = scene_with_workspace();
        apply(&mut scene, &seed_ops(ws));
        let toolbar = saved(&scene, ws)
            .into_iter()
            .find(|e| e.kind == Kind::Toolbar)
            .unwrap()
            .pid;
        let bell = crate::boards::bell_pid(&scene, ws).unwrap();
        let pin = crate::boards::bell_pin();

        for (width, x, upgrades) in [
            (760.0, 746.0, true),
            (505.0, 746.0, true),
            (505.0, 507.0, true),
            (551.0, 553.0, true),
            (SIZE[0], 746.0, true),
            (760.0, 720.0, false),
            (700.0, 746.0, false),
        ] {
            let mut saved = scene.clone();
            let old_size = [width, SIZE[1]];
            let old_pin = Pin {
                offset: [x, pin.offset[1]],
                ..pin
            };
            apply(
                &mut saved,
                &[
                    SceneOp::SetPlacement {
                        pid: toolbar,
                        value: PlacementValue::Natural(old_size),
                    },
                    SceneOp::SetPlacement {
                        pid: bell,
                        value: PlacementValue::Pin(Some(old_pin)),
                    },
                ],
            );
            let ops = upgrade_corner_controls(&saved);
            apply(&mut saved, &ops);
            assert_eq!(
                saved.placements[&toolbar].natural,
                if upgrades { SIZE } else { old_size }
            );
            assert_eq!(
                saved.placements[&bell].pin,
                Some(if upgrades { pin } else { old_pin })
            );
            assert!(upgrade_corner_controls(&saved).is_empty());
        }
        let right = Pin {
            anchor: [1.0, 1.0],
            offset: [-12.0, -8.0],
            scale: 1.0,
        };
        apply(
            &mut scene,
            &[SceneOp::SetPlacement {
                pid: toolbar,
                value: PlacementValue::Pin(Some(right)),
            }],
        );
        let ops = upgrade_corner_controls(&scene);
        apply(&mut scene, &ops);
        let area = [0.0, 0.0, 1280.0, 800.0];
        let row = screen_pin(right).place(SIZE, area);
        let button =
            screen_pin(scene.placements[&bell].pin.unwrap()).place(crate::boards::BELL_SIZE, area);
        assert_eq!(button[0] + 40.0 + 6.0, row[0] + 4.0);
        assert_eq!(button[1] + 8.0, row[1] + 4.0);
        assert!(upgrade_corner_controls(&scene).is_empty());
        apply(&mut scene, &[SceneOp::RemovePlacement(bell)]);
        assert!(upgrade_corner_controls(&scene).is_empty());
    }

    #[test]
    fn a_confirmed_removal_is_carried_out_at_the_end_of_the_turn() {
        use lince_content::harness::{StageDouble, headless_content};
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().expect("fonts"))
            .expect("content");
        let mut d = StageDouble::new(c, block, [800.0, 480.0]);
        let components = declare(d.w(), &[], 0);
        let closed: Rc<std::cell::RefCell<Vec<ItemId>>> = Rc::default();
        let seen = closed.clone();
        carry_out(
            d.w(),
            &components,
            Rc::new(move |items: &[ItemId]| seen.borrow_mut().extend_from_slice(items)),
            None,
        );
        components.model().push(Op::DeleteItems(vec![7, 8]));
        d.w()
            .add_item(9, "Other", Rc::new(|_: &mut World, _, _| {}));
        d.place(9, [0.0, 0.0], [100.0, 100.0], lince_wire::Lod::Live);
        d.pump();
        assert_eq!(
            *closed.borrow(),
            [7, 8],
            "what the items held is let go first"
        );
        let removes: Vec<&Vec<ItemId>> = d
            .shell
            .iter()
            .filter_map(|r| {
                if let lince_wire::ShellRequest::Remove { items } = r {
                    Some(items)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            removes,
            [&vec![7, 8]],
            "one removal, for the Stage to hide and save"
        );
        d.w()
            .add_item(10, "Another", Rc::new(|_: &mut World, _, _| {}));
        d.place(10, [200.0, 0.0], [100.0, 100.0], lince_wire::Lod::Live);
        d.pump();
        assert_eq!(
            d.shell
                .iter()
                .filter(|r| matches!(r, lince_wire::ShellRequest::Remove { .. }))
                .count(),
            1
        );
    }

    /// The batches the Stage saves, for the test thread.
    struct ToTest(std::sync::mpsc::Sender<lince_scene::Batch>);

    impl lince_scene::BatchSink for ToTest {
        fn push(&mut self, batch: lince_scene::Batch) {
            let _ = self.0.send(batch);
        }
        fn pump(&mut self) -> bool {
            true
        }
    }

    /// The saved elements of `ws` on the real Stage (null host, 800 × 480) with Content: placed
    /// before the first frame, declared, and their moves saved to the returned receiver.
    struct Run {
        stage: lince_stage::harness::StageHandle,
        content: std::thread::JoinHandle<()>,
        placed: Vec<Placed>,
        batches: std::sync::mpsc::Receiver<lince_scene::Batch>,
        _dynamics: lince_wire::DynamicsEnds,
    }

    fn run(scene: &Scene, ws: Pid) -> Run {
        let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
        let (stage_ends, content_ends, dynamics) = lince_wire::channels().expect("rings");
        let cfg = lince_stage::harness::NullStageConfig {
            fonts: Some(fonts.clone()),
            ..Default::default()
        };
        let saved = saved(scene, ws);
        let (tx, batches) = std::sync::mpsc::channel();
        let (stage, grants, placed) = lince_stage::harness::spawn_null(cfg, stage_ends, move |s| {
            let canvas = s.add_workspace();
            let v = s.add_view(0, canvas);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.set_workspace_pid(canvas, ws);
            s.set_batch_sink(Box::new(ToTest(tx)));
            place(s, canvas, &saved)
        })
        .expect("the null host starts");
        let declared = placed.clone();
        let content = std::thread::spawn(move || {
            let mut c = lince_content::content::Content::new(grants, fonts).expect("content");
            let _components = declare(&mut c.w, &declared, 0);
            c.run(content_ends, None);
        });
        Run {
            stage,
            content,
            placed,
            batches,
            _dynamics: dynamics,
        }
    }

    fn item_box(
        stage: &mut lince_stage::harness::StageHandle,
        item: ItemId,
    ) -> Option<([f64; 2], [f32; 2])> {
        let (tx, rx) = std::sync::mpsc::channel();
        stage.send(lince_stage::stage::proto::StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(std::time::Duration::from_secs(2))
            .expect("a reply")
    }

    fn pointer(
        stage: &mut lince_stage::harness::StageHandle,
        pos: [f64; 2],
        kind: lince_stage::stage::PointerCtl,
    ) {
        stage.send(lince_stage::stage::proto::StageCtl::Pointer {
            output: 0,
            pos,
            kind,
        });
    }

    fn settle(stage: &lince_stage::harness::StageHandle, what: &str) {
        assert!(
            stage.settle(
                std::time::Duration::from_millis(200),
                std::time::Duration::from_secs(30)
            ),
            "{what}: the screen comes to rest"
        );
    }

    #[test]
    fn the_defaults_are_pinned_from_the_first_frame_and_a_move_survives_a_restart() {
        use lince_stage::stage::PointerCtl;
        let (mut s, ws) = scene_with_workspace();
        let ops = seed(&s, ws).expect("seeded");
        apply(&mut s, &ops);
        let mut r = run(&s, ws);
        assert_eq!(
            r.placed.len(),
            Workspace::defaults().len(),
            "every default is placed"
        );
        let corner = r
            .placed
            .iter()
            .find(|p| p.kind == Kind::CornerMark)
            .expect("the corner mark")
            .clone();
        let bar = r
            .placed
            .iter()
            .find(|p| p.kind == Kind::Toolbar)
            .expect("the toolbar")
            .clone();
        settle(&r.stage, "at start");
        let c = lince_workspace::toolbar::CORNER;
        assert_eq!(
            item_box(&mut r.stage, corner.item),
            Some(([f64::from(c) / 2.0, 480.0 - f64::from(c) / 2.0], [c, c])),
            "the corner mark"
        );
        let size = lince_workspace::toolbar::SIZE;
        assert_eq!(
            item_box(&mut r.stage, bar.item),
            Some((
                [f64::from(size[0]) / 2.0, 480.0 - f64::from(size[1]) / 2.0],
                size
            )),
            "the toolbar"
        );
        let corner_at = [f64::from(c) / 2.0, 480.0 - f64::from(c) / 2.0];
        pointer(&mut r.stage, corner_at, PointerCtl::Motion);
        settle(&r.stage, "revealed");
        use lince_workspace::toolbar::{CONTROL_H, EDIT_W, PAD};
        let from = [
            f64::from(PAD + EDIT_W / 2.0),
            480.0 - f64::from(PAD + CONTROL_H / 2.0),
        ];
        pointer(&mut r.stage, from, PointerCtl::Motion);
        pointer(
            &mut r.stage,
            from,
            PointerCtl::Press {
                button: lince_wire::button::RIGHT,
            },
        );
        for k in 1..=16 {
            let f = f64::from(k) / 16.0;
            pointer(
                &mut r.stage,
                [from[0] + 40.0 * f, from[1] - 160.0 * f],
                PointerCtl::Motion,
            );
        }
        pointer(
            &mut r.stage,
            [from[0] + 40.0, from[1] - 160.0],
            PointerCtl::Release {
                button: lince_wire::button::RIGHT,
            },
        );
        let batch = r
            .batches
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the move is saved");
        let moved = Pin {
            anchor: [0.0, 1.0],
            offset: [40.0, -160.0],
            scale: 1.0,
        };
        assert_eq!(
            batch.ops,
            [SceneOp::SetPlacement {
                pid: bar.pid,
                value: lince_scene::PlacementValue::Pin(Some(moved))
            }]
        );
        assert!(batch.group > 0, "a user's action is one undo group");
        settle(&r.stage, "after the move");
        let bar_moved = (
            [
                f64::from(size[0]) / 2.0 + 40.0,
                480.0 - f64::from(size[1]) / 2.0 - 160.0,
            ],
            size,
        );
        assert_eq!(item_box(&mut r.stage, bar.item), Some(bar_moved));
        assert_eq!(
            item_box(&mut r.stage, corner.item),
            Some((corner_at, [c, c])),
            "the corner mark stays"
        );
        r.stage.stop().expect("a clean stop");
        r.content.join().expect("content stops");

        apply(&mut s, &batch.ops);
        let mut r = run(&s, ws);
        let corner = r
            .placed
            .iter()
            .find(|p| p.kind == Kind::CornerMark)
            .expect("the corner mark")
            .clone();
        let bar = r
            .placed
            .iter()
            .find(|p| p.kind == Kind::Toolbar)
            .expect("the toolbar")
            .clone();
        settle(&r.stage, "after the restart");
        assert_eq!(
            item_box(&mut r.stage, bar.item),
            Some(bar_moved),
            "the toolbar where it was left"
        );
        assert_eq!(
            item_box(&mut r.stage, corner.item),
            Some((corner_at, [c, c])),
            "the corner mark where it was"
        );
        assert!(r.batches.try_recv().is_err(), "restoring saves nothing");
        r.stage.stop().expect("a clean stop");
        r.content.join().expect("content stops");
    }
}
