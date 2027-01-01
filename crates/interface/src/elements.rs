use lince_content::reactive::RtExt;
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
use lince_workspace::toolbar::Control;
use lince_workspace::{Kind, Placement as Place, Show, Workspace};
use std::rc::Rc;

pub const SEEDED: &str = "elements.seeded";

pub(crate) struct ToolbarChange {
    pub entry: ItemId,
    buttons: Vec<ItemId>,
    bell: bool,
}

pub(crate) fn toolbar_commands(
    w: &mut World,
    components: &Workspace,
    adder: &crate::adding::Adder,
) {
    use lince_wire::screen::command;
    for cmd in [command::GROUP, command::UNGROUP] {
        let (adder, model) = (adder.clone(), components.model());
        w.on_command(
            cmd,
            Rc::new(move |w, target, _| {
                let Some((Kind::Toolbar | Kind::ToolbarButton(_), ws)) =
                    target.and_then(|item| model.control(w, item))
                else {
                    return;
                };
                if w.peek(model.editing_controls) != Some(Some(ws)) {
                    return;
                }
                let controls = w.peek(model.controls).unwrap_or_default();
                let same = controls.iter().filter(|c| c.2 == ws);
                let Some(entry) = same.clone().find(|c| c.1 == Kind::Toolbar).map(|c| c.0) else {
                    return;
                };
                let buttons: Vec<_> = same
                    .filter(|c| matches!(c.1, Kind::ToolbarButton(_)))
                    .map(|c| c.0)
                    .collect();
                if buttons.is_empty() == (cmd == command::UNGROUP) {
                    adder.toolbar(ToolbarChange {
                        entry,
                        buttons,
                        bell: model.toolbar_has_bell(entry),
                    });
                }
            }),
        );
    }
}

impl ToolbarChange {
    pub(crate) fn operations<H: Host>(
        &self,
        stage: &Stage<H>,
        workspace: Pid,
        area: [f32; 4],
        origin: [f32; 2],
    ) -> Option<Vec<SceneOp>> {
        let toolbar = stage.item_pid(self.entry)?;
        let buttons = self
            .buttons
            .iter()
            .map(|&b| stage.item_pid(b))
            .collect::<Option<Vec<_>>>()?;
        Some(toolbar_placements(
            workspace, toolbar, area, origin, self.bell, &buttons,
        ))
    }
}

fn toolbar_placements(
    workspace: Pid,
    toolbar: Pid,
    area: [f32; 4],
    origin: [f32; 2],
    bell: bool,
    detached: &[Pid],
) -> Vec<SceneOp> {
    use lince_workspace::toolbar::{CONTROL_H, CONTROLS, EDIT_W, GAP, PAD, ROW_H, SIZE};
    let mut ops = Vec::new();
    let separate = detached.is_empty();
    let size = if separate {
        [EDIT_W + 2.0 * PAD, ROW_H]
    } else {
        SIZE
    };
    ops.push(SceneOp::SetPlacement {
        pid: toolbar,
        value: PlacementValue::Natural(size),
    });
    if !separate {
        ops.extend(detached.iter().copied().map(SceneOp::RemovePlacement));
        return ops;
    }
    let [left, top, width, height] = area;
    let mut x = origin[0] + EDIT_W + GAP;
    let mut y = origin[1] - ROW_H;
    let dy = if y - top >= height * 0.5 {
        -ROW_H
    } else {
        ROW_H
    };
    for (control, width_px) in CONTROLS
        .into_iter()
        .chain(bell.then_some((Control::Notifications, CONTROL_H)))
    {
        let size = [width_px + 2.0 * PAD, ROW_H];
        if x + size[0] > left + width {
            x = left;
            y += dy;
        }
        let name = kind_name(Kind::ToolbarButton(control));
        let mut p = Placement::new(
            Pid::generate(),
            workspace,
            Content::Native {
                kind: Text::from(name),
            },
            WorldPos::ORIGIN,
            size,
        );
        p.pin = Some(scene_pin(lince_workspace::BOTTOM_LEFT.moved_to(
            [x, y],
            size,
            area,
        )));
        p.layer = lince_wire::screen::layer::CORNER;
        p.summary.title = Text::from(name.trim_start_matches("workspace."));
        ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: p,
            at: ZAt::Top,
            area: None,
            settings: Vec::new(),
        })));
        x += width_px + GAP;
    }
    ops
}

const FILL_NATURAL: [f32; 2] = [640.0, 480.0];
const POPUP_NATURAL: [f32; 2] = [240.0, 40.0];

const KINDS: [(Kind, &str); 19] = [
    (Kind::CornerMark, "workspace.corner-mark"),
    (Kind::Toolbar, "workspace.toolbar"),
    (Kind::ToolbarButton(Control::Focus), "workspace.focus"),
    (Kind::ToolbarButton(Control::Tiling), "workspace.tiling"),
    (Kind::ToolbarButton(Control::View), "workspace.view"),
    (Kind::ToolbarButton(Control::Floor), "workspace.floor"),
    (Kind::ToolbarButton(Control::Recenter), "workspace.recenter"),
    (
        Kind::ToolbarButton(Control::BringHere),
        "workspace.bring-here",
    ),
    (Kind::ToolbarButton(Control::ZoomOut), "workspace.zoom-out"),
    (Kind::ToolbarButton(Control::Percent), "workspace.percent"),
    (Kind::ToolbarButton(Control::ZoomIn), "workspace.zoom-in"),
    (
        Kind::ToolbarButton(Control::Shortcuts),
        "workspace.shortcuts",
    ),
    (
        Kind::ToolbarButton(Control::Notifications),
        "workspace.notifications",
    ),
    (Kind::EditPanel, "workspace.edit-panel"),
    (Kind::Palette, "workspace.palette"),
    (Kind::DeleteDialog, "workspace.delete-dialog"),
    (Kind::Tooltip, "workspace.tooltip"),
    (Kind::Tutorial, "workspace.tutorial"),
    (Kind::Overview { monitor: None }, "workspace.overview"),
];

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

pub(crate) fn upgrade_corner_controls(scene: &Scene) -> Vec<SceneOp> {
    use lince_workspace::toolbar::{CORNER, REVEAL_MS, SIZE};

    let mut ops = Vec::new();
    for workspace in scene.workspaces_in_order() {
        let placed = |name: &str| {
            workspace
                .z_order
                .iter()
                .filter_map(|pid| scene.placements.get(pid))
                .find(|p| matches!(&p.content, Content::Native { kind } if &**kind == name))
        };
        if let Some(handle) = placed(crate::records::drawer::HANDLE)
            && handle.natural == [32.0, 48.0]
            && let Some(mut pin) = handle.pin
            && pin.anchor == [1.0, 0.5]
            && pin.offset == [0.0; 2]
            && pin.scale == 1.0
        {
            pin.anchor = [1.0, 1.0];
            for value in [
                PlacementValue::Pin(Some(pin)),
                PlacementValue::Natural([CORNER; 2]),
                PlacementValue::Layer(lince_wire::screen::layer::CORNER),
            ] {
                ops.push(SceneOp::SetPlacement { pid: handle.pid, value });
            }
        }
        if let Some(panel) = placed(kind_name(Kind::EditPanel))
            && panel.natural == FILL_NATURAL
            && panel.flags == PlacementFlags::default().with(PlacementFlags::MAXIMISED, true)
            && panel.pin == Some(scene_pin(ScreenPin::at([0.0, 0.0])))
        {
            for value in [
                PlacementValue::Flags(PlacementFlags::default()),
                PlacementValue::Natural(lince_workspace::edit::SIZE),
            ] {
                ops.push(SceneOp::SetPlacement { pid: panel.pid, value });
            }
        }
        let Some(bar) = placed(kind_name(Kind::Toolbar)) else {
            continue;
        };
        if let Visibility::Reveal {
            trigger,
            hide_ms: 1000,
        } = bar.visibility
        {
            ops.push(SceneOp::SetPlacement {
                pid: bar.pid,
                value: PlacementValue::Visibility(Visibility::Reveal {
                    trigger,
                    hide_ms: REVEAL_MS,
                }),
            });
        }
        if bar.flags != PlacementFlags::default()
            || bar.natural[1] != SIZE[1]
            || ![760.0, 505.0, 551.0, 553.0, SIZE[0]].contains(&bar.natural[0])
        {
            continue;
        }
        let Some(bell) = crate::boards::bell_pid(scene, workspace.pid)
            .and_then(|pid| scene.placements.get(&pid))
        else {
            continue;
        };
        let Some(pin) = bell.pin else { continue };
        if bell.natural != crate::boards::BELL_SIZE
            || bell.flags != PlacementFlags::default()
            || pin.anchor != [0.0, 1.0]
            || pin.scale != 1.0
            || pin.offset[1] != -lince_boards::notifications::BELL_BOTTOM
            || ![746.0, 507.0, 553.0, 555.0].contains(&pin.offset[0])
            || bell.visibility != bar.visibility
            || bell.layer != lince_wire::screen::layer::CORNER
            || scene.revealed_by(bell.pid).next().is_some()
        {
            continue;
        }
        ops.push(SceneOp::RemovePlacement(bell.pid));
        ops.push(SceneOp::Setting {
            pid: workspace.pid,
            key: Text::from(crate::boards::TOOLBAR_BELL),
            value: Some(Value::Bool(true)),
        });
        if bar.natural != SIZE {
            ops.push(SceneOp::SetPlacement {
                pid: bar.pid,
                value: PlacementValue::Natural(SIZE),
            });
        }
    }
    ops
}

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

pub fn seed_ops(workspace: Pid) -> Vec<SceneOp> {
    seed_ops_with(workspace, |_| true)
}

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
            Place::Fill(CoverRect::Output | CoverRect::Workspace) => (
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

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub pid: Pid,
    pub kind: Kind,
    pub title: String,
    pub natural: [f32; 2],
    pub pin: Option<ScreenPin>,
    pub flags: PlacementFlags,
    pub layer: u8,
    pub visibility: Visibility,
    pub toolbar_bell: bool,
}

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
                toolbar_bell: matches!(
                    kind,
                    Kind::Toolbar | Kind::ToolbarButton(Control::Notifications)
                ) && matches!(
                    scene
                        .settings
                        .get(&(workspace, Text::from(crate::boards::TOOLBAR_BELL))),
                    Some(Value::Bool(true))
                ),
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub item: ItemId,
    pub pid: Pid,
    pub kind: Kind,
    pub title: String,
    toolbar_bell: bool,
}

impl Placed {
    pub fn declare(&self, w: &mut World, components: &Workspace, workspace: u8) {
        let bell = self
            .toolbar_bell
            .then(|| crate::boards::toolbar_bell(w))
            .flatten();
        components.declare_with(w, self.item, self.kind, &self.title, workspace, bell);
    }
}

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
        if s.kind == Kind::EditPanel {
            stage.set_workspace_control(
                item,
                lince_workspace::edit::panel_control(lince_workspace::edit::WIDTH),
            );
        }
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
            toolbar_bell: s.toolbar_bell,
        })
        .collect()
}

pub fn declare(w: &mut World, placed: &[Placed], workspace: u8) -> Workspace {
    let env = lince_workspace::Env {
        folders: Some(std::sync::Arc::new(crate::folders::LocalFolders)),
        ..lince_workspace::Env::default()
    };
    let components = Workspace::install(w, env);
    for p in placed {
        p.declare(w, &components, workspace);
    }
    components
}

pub fn carry_out(
    w: &mut World,
    components: &Workspace,
    closing: Rc<dyn Fn(&[ItemId])>,
    rest: Option<crate::workspace::Run>,
) {
    let model = components.model();
    w.on_turn_end(Rc::new(move |w: &mut World| {
        for (op, origin) in model.take_routed_ops() {
            let items = match op {
                Op::DeleteItems(items) => items,
                Op::RemoveItem(item) => vec![item],
                Op::AddItem { kind } => {
                    crate::store::add_item_in(w, &kind, origin.map(|l| l.workspace));
                    continue;
                }
                Op::OpenGallery => {
                    crate::gallery::open(w);
                    continue;
                }
                op => {
                    if let Some(rest) = &rest {
                        rest(w, op, origin);
                    }
                    continue;
                }
            };
            let items: Vec<_> = items
                .into_iter()
                .filter(|&i| model.control(w, i).is_none())
                .collect();
            if items.is_empty() {
                continue;
            }
            closing(&items);
            w.remove(&items);
            crate::store::forget(w, &items);
        }
    }));
}

#[cfg(test)]
pub(crate) fn wait_for_toolbar(stage: &mut lince_stage::harness::StageHandle, item: ItemId) {
    use lince_stage::stage::proto::StageCtl;
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (tx, rx) = std::sync::mpsc::channel();
        stage.send(StageCtl::HitProbe { item, reply: tx });
        let probe = rx.recv_timeout(Duration::from_secs(2)).expect("hit map");
        if let Some((turn, _)) = probe.maps.first()
            && probe.flipped_turn.first().is_some_and(|f| f >= turn)
        {
            return;
        }
        assert!(Instant::now() < deadline, "the toolbar became clickable");
        std::thread::sleep(Duration::from_millis(5));
    }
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
                hide_ms: 200
            }
        );
        assert_eq!(bar.natural, lince_workspace::toolbar::SIZE);
        let panel = saved
            .iter()
            .find(|e| e.kind == Kind::EditPanel)
            .expect("the panel");
        assert_eq!(panel.flags, PlacementFlags::default());
        assert_eq!(panel.visibility, Visibility::EditMode);
        assert_eq!(panel.natural, lince_workspace::edit::SIZE);
        assert_eq!(panel.pin, Some(ScreenPin::at([0.0, 0.0])));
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
        assert_eq!(
            s.revealed_by(corner.pid).map(|p| p.pid).collect::<Vec<_>>(),
            [bar.pid]
        );
        apply(&mut s, &[SceneOp::RemovePlacement(bar.pid)]);
        assert_eq!(seed(&s, ws), None);
        assert_eq!(
            saved_kinds(&s, ws)
                .iter()
                .filter(|k| **k == Kind::Toolbar)
                .count(),
            0
        );
        assert!(s.revealed_by(corner.pid).next().is_none());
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
    fn the_original_record_handle_moves_to_the_same_corner_as_a_new_handle() {
        let (mut s, ws) = scene_with_workspace();
        apply(&mut s, &crate::records::seed_ops(ws, None));
        let pid = s.workspaces[&ws].z_order[0];
        let handle = &s.placements[&pid];
        let target = (handle.pin, handle.natural, handle.layer);
        let mut pin = handle.pin.unwrap();
        assert_eq!(pin.anchor, [1.0, 1.0]);
        assert_eq!(handle.natural, [lince_workspace::toolbar::CORNER; 2]);
        pin.anchor[1] = 0.5;
        for value in [
            PlacementValue::Pin(Some(pin)),
            PlacementValue::Natural([32.0, 48.0]),
            PlacementValue::Layer(lince_wire::screen::layer::MENU),
        ] {
            apply(&mut s, &[SceneOp::SetPlacement { pid, value }]);
        }
        let ops = upgrade_corner_controls(&s);
        apply(&mut s, &ops);
        let handle = &s.placements[&pid];
        assert_eq!((handle.pin, handle.natural, handle.layer), target);
        assert!(upgrade_corner_controls(&s).is_empty());
        s.check().unwrap();
    }

    #[test]
    fn a_full_screen_edit_panel_gets_its_own_bounds_once() {
        let (mut s, ws) = scene_with_workspace();
        apply(&mut s, &seed_ops(ws));
        let pid = saved(&s, ws)
            .iter()
            .find(|p| p.kind == Kind::EditPanel)
            .unwrap()
            .pid;
        for value in [
            PlacementValue::Natural(FILL_NATURAL),
            PlacementValue::Flags(PlacementFlags::default().with(PlacementFlags::MAXIMISED, true)),
        ] {
            apply(&mut s, &[SceneOp::SetPlacement { pid, value }]);
        }
        let ops = upgrade_corner_controls(&s);
        apply(&mut s, &ops);
        let panel = &s.placements[&pid];
        assert_eq!(panel.natural, lince_workspace::edit::SIZE);
        assert_eq!(panel.flags, PlacementFlags::default());
        assert!(upgrade_corner_controls(&s).is_empty());
        s.check().unwrap();
    }

    #[test]
    fn the_default_bell_joins_the_strip_and_a_custom_pin_is_preserved() {
        use lince_workspace::toolbar::{REVEAL_MS, SIZE};

        for (x, merge) in [(555.0, true), (720.0, false)] {
            let (mut scene, ws) = scene_with_workspace();
            let ops = seed_ops_with(ws, |_| false);
            apply(&mut scene, &ops);
            apply(&mut scene, &crate::boards::seed_ops(ws, None));
            let elements = saved(&scene, ws);
            let toolbar = elements
                .iter()
                .find(|e| e.kind == Kind::Toolbar)
                .unwrap()
                .pid;
            let trigger = elements
                .iter()
                .find(|e| e.kind == Kind::CornerMark)
                .unwrap()
                .pid;
            let bell = crate::boards::bell_pid(&scene, ws).unwrap();
            let pin = Pin {
                anchor: [0.0, 1.0],
                offset: [x, -4.0],
                scale: 1.0,
            };
            let visibility = PlacementValue::Visibility(Visibility::Reveal {
                trigger,
                hide_ms: 1000,
            });
            apply(
                &mut scene,
                &[
                    SceneOp::SetPlacement {
                        pid: toolbar,
                        value: PlacementValue::Natural([553.0, 48.0]),
                    },
                    SceneOp::SetPlacement {
                        pid: toolbar,
                        value: visibility.clone(),
                    },
                    SceneOp::SetPlacement {
                        pid: bell,
                        value: visibility,
                    },
                    SceneOp::SetPlacement {
                        pid: bell,
                        value: PlacementValue::Pin(Some(pin)),
                    },
                ],
            );
            let ops = upgrade_corner_controls(&scene);
            apply(&mut scene, &ops);
            let bar = saved(&scene, ws)
                .into_iter()
                .find(|e| e.kind == Kind::Toolbar)
                .unwrap();
            assert_eq!(bar.toolbar_bell, merge);
            assert_eq!(
                bar.visibility,
                Visibility::Reveal {
                    trigger,
                    hide_ms: REVEAL_MS
                }
            );
            if merge {
                assert_eq!(bar.natural, SIZE);
                assert!(!scene.placements.contains_key(&bell));
            } else {
                assert_eq!(scene.placements[&bell].pin, Some(pin));
            }
            assert!(upgrade_corner_controls(&scene).is_empty());
            scene.check().expect("consistent");
        }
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

    struct ToTest(std::sync::mpsc::Sender<lince_scene::Batch>);

    impl lince_scene::BatchSink for ToTest {
        fn push(&mut self, batch: lince_scene::Batch) {
            let _ = self.0.send(batch);
        }
        fn pump(&mut self) -> bool {
            true
        }
    }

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
            crate::boards::install(&mut c.w, 0);
            let components = declare(&mut c.w, &declared, 0);
            c.w.on_shell(Rc::new(move |w, ev| {
                if matches!(
                    ev,
                    lince_content::world::ShellEvent::Mode { edit: true, .. }
                ) {
                    components.model().edit_controls(w, Some(0));
                }
            }));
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
    fn separating_and_regrouping_the_toolbar_preserves_the_edit_entry_and_trigger() {
        let (mut s, ws) = scene_with_workspace();
        apply(&mut s, &seed_ops(ws));
        let defaults = saved(&s, ws);
        let entry = defaults.iter().find(|e| e.kind == Kind::Toolbar).unwrap();
        let area = [0.0, 0.0, 400.0, 480.0];
        let origin = [0.0, 480.0];
        let ops = toolbar_placements(ws, entry.pid, area, origin, true, &[]);
        apply(&mut s, &ops);
        let split = saved(&s, ws);
        let buttons: Vec<_> = split
            .iter()
            .filter(|e| matches!(e.kind, Kind::ToolbarButton(_)))
            .collect();
        assert_eq!(buttons.len(), lince_workspace::toolbar::CONTROLS.len() + 1);
        for button in &buttons {
            let [x, y, w, h] = button.pin.unwrap().place(button.natural, area);
            assert!(x >= 0.0 && y >= 0.0 && x + w <= area[2] && y + h <= area[3]);
        }
        assert_eq!(s.placements[&entry.pid].natural, [48.0, 48.0]);
        assert_eq!(s.placements[&entry.pid].visibility, entry.visibility);
        s.check().expect("consistent");
        let items = buttons.iter().map(|e| e.pid).collect::<Vec<_>>();
        apply(
            &mut s,
            &toolbar_placements(ws, entry.pid, area, origin, true, &items),
        );
        assert_eq!(saved(&s, ws), defaults);
        s.check().expect("consistent");
    }

    #[test]
    fn the_defaults_are_pinned_from_the_first_frame_and_a_move_survives_a_restart() {
        use lince_stage::stage::PointerCtl;
        let (mut s, ws) = scene_with_workspace();
        let ops = seed(&s, ws).expect("seeded");
        apply(&mut s, &ops);
        apply(
            &mut s,
            &[SceneOp::Setting {
                pid: ws,
                key: Text::from(crate::boards::TOOLBAR_BELL),
                value: Some(Value::Bool(true)),
            }],
        );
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
        wait_for_toolbar(&mut r.stage, bar.item);
        settle(&r.stage, "revealed");
        r.stage
            .send(lince_stage::stage::proto::StageCtl::EditMode { on: true });
        settle(&r.stage, "editing controls");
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
