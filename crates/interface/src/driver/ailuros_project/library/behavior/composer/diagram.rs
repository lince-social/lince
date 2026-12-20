//! Paged wiring view. Every node has a stable number in button order.
//! The upper leg of each symbol is the first pin. Only dots join wires.
use super::*;
use crate::driver::ailuros_project::library::draw::{Canvas, blank_png};
use lince_content::{
    image::ImageFit,
    rows::{Role, Semantics},
    style::{LayoutStyle, Visual},
};

const SIZE: [u32; 2] = [448, 264];
pub(super) const GOLD: [u8; 4] = [255, 193, 92, 255];
pub(super) const BLUE: [u8; 4] = [99, 215, 232, 255];
const INK: [u8; 4] = [226, 230, 232, 255];
const DIM: [u8; 4] = [103, 125, 146, 255];
const ROWS: usize = 6;

pub(super) fn picture(
    w: &mut World,
    p: NodeIdx,
    v: &Rc<Castle>,
    title: &'static str,
    draw: impl Fn(&mut Canvas, &mut World, &Editor) + 'static,
) {
    let image = w.image_from_bytes(Arc::<[u8]>::from(blank_png(SIZE)));
    let node = w.image(
        p,
        LayoutStyle::default().fixed(SIZE[0] as f32, SIZE[1] as f32),
        Visual::NONE,
        image,
        ImageFit::Fill,
    );
    w.semantics(
        node,
        Semantics {
            role: Role::Image,
            name: Some(title.into()),
            ..Default::default()
        },
    );
    let view = v.clone();
    w.effect(move |w| {
        let mut c = Canvas::new(SIZE);
        if let Some(s) = view.shared(w) {
            let _ = w.get(s.turn);
            draw(&mut c, w, &s.work.library.composer.borrow());
        }
        w.set_image_pixels(image, SIZE, c.done())
    });
}

fn index(c: &mut Canvas, x: i64, y: i64, n: usize, color: [u8; 4]) {
    const DIGITS: [u8; 10] = [0x3f, 6, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 7, 0x7f, 0x6f];
    let lines = [
        (0, 0, 4, 0),
        (4, 0, 4, 4),
        (4, 4, 4, 8),
        (0, 8, 4, 8),
        (0, 4, 0, 8),
        (0, 0, 0, 4),
        (0, 4, 4, 4),
    ];
    let digits = n.to_string();
    for (i, d) in digits.bytes().enumerate() {
        let left = x - ((digits.len() as i64) * 6 - 2) / 2 + i as i64 * 6;
        for (j, (a, b, u, v)) in lines.into_iter().enumerate() {
            if DIGITS[(d - b'0') as usize] & (1 << j) != 0 {
                c.line([left + a, y + b], [left + u, y + v], color);
            }
        }
    }
}
fn symbol(c: &mut Canvas, y: i64, kind: &str) {
    let mut path = |points: &[(i64, i64)]| {
        for pair in points.windows(2) {
            let [(x0, y0), (x1, y1)] = [pair[0], pair[1]];
            c.line([364 + x0, y + y0], [364 + x1, y + y1], INK)
        }
    };
    match kind {
        "capacitor" => {
            path(&[(-21, 0), (-3, 0)]);
            path(&[(-3, -8), (-3, 8)]);
            path(&[(3, -8), (3, 8)]);
            path(&[(3, 0), (21, 0)]);
        }
        "switch" => {
            path(&[(-21, 0), (-11, 0), (8, -9)]);
            path(&[(10, 0), (21, 0)]);
            for x in [353, 374] {
                c.disc([x, y], 2, INK, true)
            }
        }
        "inductor" => {
            path(&[(-21, 0), (-16, 0)]);
            for x in [-16, -8, 0, 8] {
                path(&[(x, 0), (x + 1, -5), (x + 4, -7), (x + 7, -5), (x + 8, 0)])
            }
            path(&[(16, 0), (21, 0)]);
        }
        "diode" => {
            path(&[(-21, 0), (-7, 0), (-7, -8), (7, 0), (-7, 8), (-7, 0)]);
            path(&[(7, -8), (7, 8)]);
            path(&[(7, 0), (21, 0)]);
        }
        _ => path(&[
            (-21, 0),
            (-15, 0),
            (-12, -6),
            (-6, 6),
            (0, -6),
            (6, 6),
            (12, -6),
            (15, 0),
            (21, 0),
        ]),
    }
}
fn slice(w: &mut World, page: NodeIdx, d: &Definition) -> (usize, usize) {
    let count = d.elements.len().div_ceil(ROWS).max(1);
    let n = string(w, page)
        .parse::<usize>()
        .unwrap_or(1)
        .clamp(1, count);
    ((n - 1) * ROWS, count)
}
pub(super) fn wires(w: &mut World, p: NodeIdx, v: &Rc<Castle>) {
    let [page] = fields(w, p, [("Wiring page", "1", 55.)]);
    picture(
        w,
        p,
        v,
        "Element wiring by terminal number",
        move |c, w, editor| {
            let Ok(d) = editor.graph().and_then(|g| g.definition()) else {
                return;
            };
            let (start, _) = slice(w, page, &d);
            let rows = d.elements.iter().skip(start).take(ROWS).collect::<Vec<_>>();
            let mut columns = std::collections::BTreeMap::new();
            for (i, n) in d.ports.iter().chain(d.private()).enumerate() {
                if !rows.iter().any(|r| r.pins.contains(n)) {
                    continue;
                }
                let x = 16 + columns.len() as i64 * 26;
                columns.insert(n, x);
                let chosen = editor.selection.contains(n);
                let color = if chosen { GOLD } else { BLUE };
                index(c, x, 7, i + 1, color);
                if i < d.ports.len() {
                    c.rect([x - 4, 21], [x + 4, 29], color, chosen)
                } else {
                    c.disc([x, 25], 4, color, chosen)
                }
                c.line([x, 30], [x, 254], if chosen { GOLD } else { DIM });
            }
            for (i, r) in rows.iter().enumerate() {
                let [a, b] = r.pins.as_slice() else { continue };
                let (Some(&a), Some(&b)) = (columns.get(a), columns.get(b)) else {
                    continue;
                };
                let y = 48 + i as i64 * 38;
                for (x, end, t) in [(a, 329, y - 10), (b, 399, y + 10)] {
                    c.line([x, t], [end, t], BLUE);
                    c.disc([x, t], 3, BLUE, true);
                    c.line([end, t], [end, y], BLUE);
                }
                c.line([329, y], [343, y], INK);
                c.line([385, y], [399, y], INK);
                symbol(c, y, &r.kind);
                index(c, 425, y - 4, start + i + 1, INK);
            }
        },
    );
    let v = v.clone();
    look::status(w, p, "Wiring legend", move |w| {
        let Some(s) = v.shared(w) else {
            return "Choose a project to draw a behavior.".into();
        };
        let _ = w.get(s.turn);
        let Ok(d) = s
            .work
            .library
            .composer
            .borrow()
            .graph()
            .and_then(|g| g.definition())
        else {
            return "Start a drawing.".into();
        };
        let (start, pages) = slice(w, page, &d);
        let mut notes = vec![format!(
            "Page {} of {pages} · □ terminal · ○ internal · ● junction · upper wire first",
            1 + start / ROWS
        )];
        for (i, e) in d.elements.iter().enumerate().skip(start).take(ROWS) {
            notes.push(format!(
                "{}  {} · {} · {}",
                i + 1,
                e.id,
                e.kind,
                e.pins.join(" → ")
            ));
        }
        notes.join("\n").into()
    });
}
