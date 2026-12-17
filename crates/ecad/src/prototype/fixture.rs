//! A small 2.54 mm bench with distinct strip, socket and perfboard surfaces.
use super::*;
use crate::{Board, Copper, Design, Instance, Land, Module, Part, Role, Shape, Side, Terminal};

pub const PITCH: i64 = 2_540_000;

impl Layout {
    pub fn bench() -> Self {
        let mut holes = BTreeMap::new();
        let mut add = |name: String, group: String, grid: Point, surface| {
            holes.insert(
                name,
                Hole {
                    group,
                    at: grid.map(|v| v * PITCH),
                    surface,
                },
            );
        };
        for row in 0..4 {
            for (col, letter) in ('A'..='J').enumerate() {
                let left = col < 5;
                let x = col as i64 + if left { 0 } else { 2 };
                add(
                    format!("bb.{letter}{}", row + 1),
                    format!("bb.{}{}", if left { "left" } else { "right" }, row + 1),
                    [x, row],
                    Surface::Breadboard,
                );
            }
            for (rail, x) in [("plus", -2), ("minus", 13)] {
                add(
                    format!("bb.{rail}{}", row + 1),
                    format!("bb.{rail}.{}", if row < 2 { "upper" } else { "lower" }),
                    [x, row],
                    Surface::Breadboard,
                );
            }
        }
        for (i, x, y) in [(1, 20, 0), (2, 20, 1), (3, 23, 1), (4, 23, 0)] {
            let name = format!("socket.{i}");
            add(name.clone(), name.clone(), [x, y], Surface::Socket);
            let tail_x = if x == 20 { 18 } else { 25 };
            add(
                format!("socket.post{i}"),
                name,
                [tail_x, y],
                Surface::SocketPost,
            );
        }
        for x in 0..3 {
            for y in 0..2 {
                let name = format!("perf.{}{}", ['A', 'B', 'C'][x], y + 1);
                add(name.clone(), name, [30 + x as i64, y], Surface::Perfboard);
            }
        }
        Self {
            holes,
            pitch: PITCH,
        }
    }
}

/// Two independent occurrences of a four-pin package with intentionally different
/// terminal, symbol, pad and model-pin identifiers for cross-selection.
pub fn demo_document() -> Result<Document> {
    let terminals = [
        (11, "1", [0, 0]),
        (12, "2", [0, 1]),
        (13, "3", [3, 1]),
        (14, "4", [3, 0]),
    ]
    .into_iter()
    .map(|(id, n, xy)| {
        (
            id,
            Terminal {
                label: format!("lead {n}"),
                symbol_at: [0, 0],
                pin: n.into(),
                pad: format!("P{n}"),
                pins: vec![n.into()],
                model_pin: Some(format!("T{n}")),
                role: Role::Passive,
                required: true,
                offset: xy.map(|x| x * PITCH),
                diameter: 1_000_000,
                drill: 400_000,
                side: Side::Both,
                land: Land::Circle {
                    diameter: 1_000_000,
                },
                hole: crate::Hole::Round { diameter: 400_000 },
                layers: crate::LayerSet::for_side(&Side::Both),
                ..Terminal::default()
            },
        )
    })
    .collect();
    let part = Part {
        library: "Prototype bench".into(),
        version: "1".into(),
        license: "MIT".into(),
        symbol: "Four terminals".into(),
        footprint: "DIP4 7.62 mm".into(),
        terminals,
    };
    let instances = [1, 2]
        .into_iter()
        .map(|i| {
            (
                i,
                Instance::placed(1, 1, format!("U{i}"), [0, 0], [0, 0]),
            )
        })
        .collect();
    let pins = [1, 2]
        .map(|instance| Pin {
            instance,
            terminal: 11,
        })
        .into_iter()
        .collect();
    Document::new(
        115,
        Design {
            parts: BTreeMap::from([(1, part)]),
            instances,
            modules: BTreeMap::from([(
                1,
                Module {
                    parent: None,
                    ports: BTreeMap::new(),
                },
            )]),
            nets: BTreeMap::from([(
                1,
                Net {
                    name: "SIGNAL".into(),
                    pins,
                },
            )]),
            wires: BTreeMap::new(),
            board: Board {
                min: [-1, -1],
                max: [100_000_000, 100_000_000],
                copper: BTreeMap::new(),
            },
        },
    )
}

/// Both intended nets are wired on separate strips. Seat U1 one row low to
/// expose a real assembly error while leaving the intended nets unchanged.
pub fn wiring_bench() -> Result<(Document, Prototype)> {
    let mut design = demo_document()?.design().clone();
    design.nets.insert(
        2,
        Net {
            name: "RETURN".into(),
            pins: [1, 2]
                .map(|instance| Pin {
                    instance,
                    terminal: 12,
                })
                .into_iter()
                .collect(),
        },
    );
    let d = Document::new(116, design)?;
    let mut p = Prototype::new(116, &d);
    for (instance, anchor) in [(1, "bb.E2"), (2, "socket.1")] {
        p.accept(
            &d,
            p.revision(),
            &Command::Seat {
                instance,
                pose: Seat {
                    anchor_terminal: 11,
                    anchor_hole: anchor.into(),
                    quarter_turns: 0,
                },
            },
        )?;
    }
    for (id, ends) in [
        (1, ["bb.A1", "socket.post1"]),
        (2, ["bb.A2", "socket.post2"]),
    ] {
        p.accept(
            &d,
            p.revision(),
            &Command::Attach {
                id,
                wire: Jumper {
                    ends: ends.map(String::from),
                    bends: vec![],
                    rgb: if id == 1 {
                        [36, 110, 155]
                    } else {
                        [64, 64, 64]
                    },
                },
            },
        )?;
    }
    Ok((d, p))
}

/// The Ailuros divider: a three-contact header and two 1 kΩ resistors, as seven terminals on
/// three nets. The same identities carry the Commodity bench and the Custom board below.
pub const DIVIDER: Id = 2581;
/// Part ids: the header, the leaded resistor of the bench, the surface land pattern of the card.
pub const J1_TEST: Id = 1;
pub const R_LEADED: Id = 2;
pub const R_TEST: Id = 3;

fn land_terminal(
    label: &str,
    pin: &str,
    pad: &str,
    symbol_at: Point,
    offset: Point,
    land: Land,
    hole: crate::Hole,
) -> Terminal {
    let side = if hole.through() {
        Side::Both
    } else {
        Side::Top
    };
    let mut t = Terminal {
        label: label.into(),
        symbol_at,
        pin: pin.into(),
        pad: pad.into(),
        pins: vec![pin.into()],
        role: Role::Passive,
        required: true,
        offset,
        diameter: land.min_extent(),
        drill: hole.drill(),
        side: side.clone(),
        layers: crate::LayerSet::for_side(&side),
        land,
        hole,
        ..Terminal::default()
    };
    t.migrate();
    t
}

/// `Ailuros:J1_Test`: pad 1 is a 1.8 mm square with a 1 mm drill at the origin; pads 2 and 3 are
/// 1.8 mm round lands with the same drill, on a 2.54 mm pitch. All three take `*.Cu` and `*.Mask`.
pub fn j1_test() -> Part {
    let hole = crate::Hole::Round {
        diameter: 1_000_000,
    };
    let square = Land::Rect {
        size: [1_800_000, 1_800_000],
    };
    let round = Land::Circle {
        diameter: 1_800_000,
    };
    Part {
        library: "Ailuros".into(),
        version: "1".into(),
        symbol: "J1_Test".into(),
        footprint: "J1_Test".into(),
        license: "CC-BY-4.0".into(),
        terminals: BTreeMap::from([
            (
                1,
                land_terminal(
                    "VIN",
                    "1",
                    "1",
                    [0, 0],
                    [0, 0],
                    square,
                    hole.clone(),
                ),
            ),
            (
                2,
                land_terminal(
                    "SENSE",
                    "2",
                    "2",
                    [0, 2_540_000],
                    [0, 2_540_000],
                    round.clone(),
                    hole.clone(),
                ),
            ),
            (
                3,
                land_terminal("RET", "3", "3", [0, 5_080_000], [0, 5_080_000], round, hole),
            ),
        ]),
    }
}

/// The purchased leaded resistor: two 1 mm through-hole lands five pitches apart, which is what
/// the protoboard's strips accept.
pub fn r_leaded() -> Part {
    let hole = crate::Hole::Round { diameter: 800_000 };
    let land = Land::Circle {
        diameter: 1_600_000,
    };
    Part {
        library: "Ailuros".into(),
        version: "1".into(),
        symbol: "R_Leaded".into(),
        footprint: "R_Leaded_12.7mm".into(),
        license: "CC-BY-4.0".into(),
        terminals: BTreeMap::from([
            (
                1,
                land_terminal("A", "1", "1", [0, 0], [0, 0], land.clone(), hole.clone()),
            ),
            (
                2,
                land_terminal(
                    "B",
                    "2",
                    "2",
                    [2_540_000, 0],
                    [0, 5 * PITCH],
                    land,
                    hole,
                ),
            ),
        ]),
    }
}

/// `Ailuros:R_Test`: two 1.2 mm square surface pads on a 2.54 mm pitch, anchored at pad 1.
pub fn r_test() -> Part {
    let land = Land::Rect {
        size: [1_200_000, 1_200_000],
    };
    Part {
        library: "Ailuros".into(),
        version: "1".into(),
        symbol: "R_Test".into(),
        footprint: "R_Test".into(),
        license: "CC-BY-4.0".into(),
        terminals: BTreeMap::from([
            (
                1,
                land_terminal("A", "1", "1", [0, 0], [0, 0], land.clone(), crate::Hole::None),
            ),
            (
                2,
                land_terminal(
                    "B",
                    "2",
                    "2",
                    [2_540_000, 0],
                    [2_540_000, 0],
                    land,
                    crate::Hole::None,
                ),
            ),
        ]),
    }
}

fn divider_design(resistor: Part, resistor_id: Id, extent: Point) -> Design {
    let instances = [
        (1, "J1", J1_TEST, [0, 0]),
        (2, "R1", resistor_id, [20_000_000, 0]),
        (3, "R2", resistor_id, [30_000_000, 0]),
    ]
    .into_iter()
    .map(|(id, label, part, at)| {
        let placed = Instance::placed(part, 1, label.into(), at, at);
        // Each resistor states its own nominal value on the occurrence, as the sheet does.
        // The header has none: a connector has no component value.
        (id, if id == 1 { placed } else { placed.with_value("1k") })
    })
    .collect();
    let net = |name: &str, pins: &[(Id, Id)]| Net {
        name: name.into(),
        pins: pins
            .iter()
            .map(|(instance, terminal)| Pin {
                instance: *instance,
                terminal: *terminal,
            })
            .collect(),
    };
    Design {
        parts: BTreeMap::from([(J1_TEST, j1_test()), (resistor_id, resistor)]),
        instances,
        modules: BTreeMap::from([(
            1,
            Module {
                parent: None,
                ports: BTreeMap::new(),
            },
        )]),
        nets: BTreeMap::from([
            (1, net("VIN", &[(1, 1), (2, 1)])),
            (2, net("SENSE", &[(1, 2), (2, 2), (3, 1)])),
            (3, net("RET", &[(1, 3), (3, 2)])),
        ]),
        wires: BTreeMap::new(),
        board: Board {
            min: [0, 0],
            max: extent,
            copper: BTreeMap::new(),
        },
    }
}

/// The divider sheet with the purchased leaded resistors: the Commodity implementation.
pub fn divider_sheet() -> Result<Document> {
    Document::new(
        DIVIDER,
        divider_design(r_leaded(), R_LEADED, [60_000_000, 40_000_000]),
    )
}

/// A project-defined protoboard: columns A to E of each numbered row form one strip, rows are
/// isolated, and two split supply rails run beside them. The printed colour of a rail carries no
/// electrical meaning; only these groups do.
pub fn divider_layout() -> Layout {
    let mut holes = BTreeMap::new();
    for row in 1..=8i64 {
        for (column, letter) in ('A'..='E').enumerate() {
            holes.insert(
                format!("{letter}{row}"),
                Hole {
                    group: format!("row{row}"),
                    at: [column as i64 * PITCH, (row - 1) * PITCH],
                    surface: Surface::Breadboard,
                },
            );
        }
        for (rail, column) in [("plus", -2), ("minus", 6)] {
            holes.insert(
                format!("{rail}{row}"),
                Hole {
                    group: format!("rail.{rail}"),
                    at: [column * PITCH, (row - 1) * PITCH],
                    surface: Surface::Breadboard,
                },
            );
        }
    }
    Layout::from_groups(holes, PITCH).expect("the divider layout is well formed")
}

/// The divider on that protoboard, wired from `bench/contacts.csv`: J1 on A1 to A3, R1 from B1 to
/// B6, R2 from D2 to D7, W1 joining C2 to C6 and W2 joining C3 to C7.
pub fn divider_bench() -> Result<(Document, Prototype)> {
    let d = divider_sheet()?;
    let mut p = Prototype::on(DIVIDER, &d, divider_layout());
    for (instance, anchor) in [(1, "A1"), (2, "B1"), (3, "D2")] {
        p.accept(
            &d,
            p.revision(),
            &Command::Seat {
                instance,
                pose: Seat {
                    anchor_terminal: 1,
                    anchor_hole: anchor.into(),
                    quarter_turns: 0,
                },
            },
        )?;
    }
    for (id, ends) in [(1, ["C2", "C6"]), (2, ["C3", "C7"])] {
        p.accept(
            &d,
            p.revision(),
            &Command::Attach {
                id,
                wire: Jumper {
                    ends: ends.map(String::from),
                    bends: vec![],
                    rgb: [200, 40, 40],
                },
            },
        )?;
    }
    Ok((d, p))
}

/// The 40 × 25 mm Custom card: J1 on the front at (10, 5) mm, both resistors mirrored onto the
/// back at (21, 5) and (30, 7.54) mm, and the three nets routed with one through via on SENSE.
/// The three copper identities are the ones the worked example stores.
pub fn divider_board() -> Result<Document> {
    let mut design = divider_design(r_test(), R_TEST, [40_000_000, 25_000_000]);
    for (id, at, rotation, mirrored) in [
        (1, [10_000_000, 5_000_000], 0, false),
        (2, [21_000_000, 5_000_000], 90_000, true),
        (3, [30_000_000, 7_540_000], 90_000, true),
    ] {
        let i = design.instances.get_mut(&id).ok_or("missing occurrence")?;
        i.board_at = at;
        i.rotation_mdeg = rotation;
        i.mirrored = mirrored;
        i.migrate();
    }
    let track = |net: Id, at: Point, end: Point, side: Side, uuid: Option<&str>| Copper {
        net,
        at,
        shape: Shape::Track {
            end,
            width: 250_000,
            side,
        },
        uuid: uuid.map(str::to_owned),
    };
    design.board.copper = BTreeMap::from([
        (
            1,
            track(
                1,
                [10_000_000, 5_000_000],
                [21_000_000, 5_000_000],
                Side::Bottom,
                None,
            ),
        ),
        (
            2,
            track(
                2,
                [10_000_000, 7_540_000],
                [16_000_000, 7_540_000],
                Side::Top,
                Some("44d2b429-3273-4095-97bc-96f064971140"),
            ),
        ),
        (
            3,
            Copper {
                net: 2,
                at: [16_000_000, 7_540_000],
                shape: Shape::Via {
                    diameter: 800_000,
                    drill: 400_000,
                },
                uuid: Some("81140804-fca9-47b0-9d1b-18d864c4baf9".into()),
            },
        ),
        (
            4,
            track(
                2,
                [16_000_000, 7_540_000],
                [21_000_000, 7_540_000],
                Side::Bottom,
                Some("f6d207da-20a5-4e1d-a8bf-c285913c14c3"),
            ),
        ),
        (
            5,
            track(
                2,
                [21_000_000, 7_540_000],
                [30_000_000, 7_540_000],
                Side::Bottom,
                None,
            ),
        ),
        (
            6,
            track(
                3,
                [10_000_000, 10_080_000],
                [30_000_000, 10_080_000],
                Side::Bottom,
                None,
            ),
        ),
    ]);
    Document::new(DIVIDER, design)
}
