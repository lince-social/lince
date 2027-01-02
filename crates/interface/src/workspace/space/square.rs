use lince_scene::{Content, NewPlacement, Pid, Placement, SceneOp, WorldPos, ZAt};

pub(crate) fn studio(workspace: Pid) -> Vec<SceneOp> {
    let mut ops = Vec::new();
    let mut add = |title: &str,
                   content: Content,
                   at: [f64; 3],
                   size: [f32; 3],
                   colour: u32,
                   vertical: bool| {
        let mut placement = Placement::new(
            Pid::generate(),
            workspace,
            content,
            WorldPos::from_units(at),
            [size[0], size[1]],
        );
        placement.depth = size[2];
        placement.summary.colour = colour;
        placement.summary.title = title.into();
        if vertical {
            let s = std::f32::consts::FRAC_1_SQRT_2;
            placement.orientation = Some([-s, 0., 0., s]);
        }
        let settings = match &placement.content {
            Content::Native { kind } => crate::life::starting_settings(kind),
            _ => Vec::new(),
        };
        ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
            placement,
            at: ZAt::Top,
            area: None,
            settings,
        })));
    };
    let oak = 0xbd8d5dff;
    let slate = 0x364353ff;
    let plaster = 0xc5bfb2ff;
    let mut slab = |name: &str, at, size, tint| add(name, Content::Empty, at, size, tint, false);
    slab("Floor", [0., -310., 0.], [840., 620., 12.], 0x8b7560ff);
    slab("Ceiling", [0., -310., 358.], [840., 620., 18.], plaster);
    slab("Gallery wall", [0., -610., 340.], [840., 20., 340.], slate);
    for side in [-1., 1.] {
        slab(
            "Side wall",
            [side * 410., -300., 340.],
            [20., 600., 340.],
            plaster,
        );
        slab(
            "Door surround",
            [side * 265., -9., 340.],
            [310., 18., 340.],
            plaster,
        );
        slab("Skirting", [side * 396., -308., 14.], [8., 580., 14.], oak);
    }
    slab("Lintel", [0., -9., 340.], [220., 18., 40.], plaster);
    slab("Console", [-100., -559., 67.], [516., 80., 10.], oak);
    for x in [-336., -100., 136.] {
        slab("Console leg", [x, -560., 57.], [9., 65., 57.], slate);
    }
    for x in [214., 252., 290., 328., 366.] {
        slab("Acoustic fin", [x, -588., 340.], [14., 24., 340.], oak);
    }
    slab("Bench", [278., -288., 48.], [124., 218., 14.], oak);
    for y in [-376., -200.] {
        slab("Bench support", [278., y, 34.], [108., 12., 34.], slate);
    }
    add(
        "Time Castle",
        Content::Native {
            kind: crate::life::TIME_CASTLE.into(),
        },
        [-115., -590., 186.],
        [200., 200., 8.],
        0x202128ff,
        true,
    );
    ops
}
