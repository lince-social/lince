//! A small 2.54 mm bench with distinct strip, socket and perfboard surfaces.
use super::*;
use crate::{Board, Design, Instance, Module, Part, Role, Terminal};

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
        Self { holes }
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
                model_pin: Some(format!("T{n}")),
                role: Role::Passive,
                required: true,
                offset: xy.map(|x| x * PITCH),
                diameter: 1_000_000,
                drill: 400_000,
                side: Side::Both,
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
                Instance {
                    part: 1,
                    module: 1,
                    label: format!("U{i}"),
                    schematic_at: [0, 0],
                    board_at: [0, 0],
                    quarter_turns: 0,
                },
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
