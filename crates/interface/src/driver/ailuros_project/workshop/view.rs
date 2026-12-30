use super::{
    super::library::draw::{Canvas, Fit},
    model::{Frame, Setup},
};
use lince_ecad::{Document, Pin, Shape, Side, powered::Reading, routing::B43_DRIVE};
use std::sync::Arc;

pub(super) const SIZE: [u32; 2] = [612, 348];
type Ink = [u8; 4];
type Point = [i64; 2];
const NIGHT: Ink = [13, 26, 39, 255];
const GRID: Ink = [32, 54, 68, 255];
const MINT: Ink = [69, 231, 207, 255];
const AMBER: Ink = [255, 188, 77, 255];
const RED: Ink = [255, 102, 90, 255];
const PAPER: Ink = [215, 237, 234, 255];
const BLUE: Ink = [91, 152, 248, 255];
const METAL: Ink = [125, 151, 165, 255];
const SOCKET: Ink = [9, 17, 25, 255];

fn background() -> Canvas {
    let mut c = Canvas::new(SIZE);
    c.rect([0, 0], [611, 347], NIGHT, true);
    for y in (12..348).step_by(12) {
        for x in (12..612).step_by(12) {
            c.plot(x, y, GRID);
        }
    }
    c
}

fn stroke(c: &mut Canvas, from: Point, to: Point, r: i64, ink: Ink) {
    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let count = dx.abs().max(dy.abs()).max(1);
    for i in 0..=count {
        c.disc(
            [from[0] + dx * i / count, from[1] + dy * i / count],
            r,
            ink,
            true,
        );
    }
}

fn wire(c: &mut Canvas, points: &[Point], ink: Ink) {
    for (radius, color) in [(5, SOCKET), (3, ink)] {
        for p in points.windows(2) {
            stroke(c, p[0], p[1], radius, color);
        }
    }
    for at in [points[0], points[points.len() - 1]] {
        c.disc(at, 5, ink, true);
        c.disc(at, 2, PAPER, true);
    }
}

fn silk(c: &mut Canvas, at: Point, label: &str, color: Ink) {
    for (i, ch) in label.bytes().enumerate() {
        let rows = match ch {
            b'0' => [7, 5, 5, 5, 7],
            b'1' => [2, 6, 2, 2, 7],
            b'2' => [7, 1, 7, 4, 7],
            b'3' => [7, 1, 7, 1, 7],
            b'4' => [5, 5, 7, 1, 1],
            b'5' | b'S' => [7, 4, 7, 1, 7],
            b'A' => [2, 5, 7, 5, 5],
            b'B' => [6, 5, 6, 5, 6],
            b'C' => [7, 4, 4, 4, 7],
            b'D' => [6, 5, 5, 5, 6],
            b'E' => [7, 4, 6, 4, 7],
            b'G' => [7, 4, 5, 5, 7],
            b'I' => [7, 2, 2, 2, 7],
            b'J' => [7, 1, 1, 5, 2],
            b'N' => [5, 7, 7, 7, 5],
            b'Q' => [7, 5, 5, 7, 1],
            b'R' => [6, 5, 6, 5, 5],
            b'T' => [7, 2, 2, 2, 2],
            b'U' => [5, 5, 5, 5, 7],
            b'V' => [5, 5, 5, 5, 2],
            b'+' => [0, 2, 7, 2, 0],
            b'-' => [0, 0, 7, 0, 0],
            _ => [0; 5],
        };
        for (j, row) in rows.iter().enumerate() {
            for col in 0..3 {
                let x = at[0] + i as i64 * 9 + col * 2;
                let y = at[1] + j as i64 * 2;
                if row & (4 >> col) != 0 {
                    c.rect([x, y], [x + 1, y + 1], color, true);
                }
            }
        }
    }
}

pub(super) fn sensor(s: Setup, trace: &[Reading], i: usize) -> Arc<[u8]> {
    let mut c = background();
    let sample = trace[i];
    let powered = s.powered();
    c.rect([89, 26], [466, 194], SOCKET, true);
    c.rect([86, 20], [463, 188], [63, 84, 95, 255], true);
    c.rect([88, 22], [461, 184], [36, 54, 66, 255], true);
    for (y, ink) in [(35, if powered { RED } else { METAL }), (171, BLUE)] {
        c.rect([108, y - 1], [450, y + 1], ink, true);
        silk(&mut c, [94, y - 5], if y == 35 { "+" } else { "-" }, ink);
    }
    for x in (110..455).step_by(14) {
        for y in [48, 66, 80, 94, 116, 130, 144, 158] {
            c.rect([x - 3, y - 3], [x + 3, y + 3], [75, 96, 107, 255], true);
            c.rect([x - 2, y - 2], [x + 2, y + 2], SOCKET, true);
        }
    }
    c.rect([94, 103], [453, 107], NIGHT, true);
    let sx = if s.target { 53 } else { 21 };
    c.rect(
        [sx - 7, 57],
        [sx + 7, 145],
        if s.target { MINT } else { METAL },
        true,
    );
    for y in [80, 122] {
        for x in (sx + 12..111).step_by(8) {
            c.line(
                [x, y],
                [x + 3, y],
                if s.target && powered { MINT } else { GRID },
            );
        }
    }
    c.rect([104, 58], [164, 144], [17, 99, 96, 255], true);
    for y in [80, 122] {
        for (r, ink) in [
            (18, METAL),
            (15, SOCKET),
            (12, [47, 74, 94, 255]),
            (8, NIGHT),
        ] {
            c.disc([131, y], r, ink, true);
        }
        c.disc(
            [127, y - 4],
            3,
            if sample.gate_v > 1. { MINT } else { METAL },
            true,
        );
    }
    wire(
        &mut c,
        &[[152, 66], [152, 45], [162, 35]],
        if powered { RED } else { METAL },
    );
    wire(&mut c, &[[152, 130], [152, 158], [165, 171]], BLUE);
    wire(&mut c, &[[166, 94], [181, 79], [209, 79], [224, 94]], MINT);
    wire(
        &mut c,
        &[[239, 35], [239, 66], [253, 80]],
        if powered { RED } else { METAL },
    );
    wire(&mut c, &[[239, 130], [239, 158], [226, 171]], BLUE);
    for x in (226..315).step_by(14) {
        c.rect([x - 3, 76], [x + 3, 133], METAL, true);
    }
    c.rect([213, 85], [324, 126], SOCKET, true);
    c.rect([216, 87], [321, 123], [28, 33, 43, 255], true);
    silk(&mut c, [248, 100], "B43", PAPER);
    c.disc([226, 96], 3, METAL, true);
    c.disc(
        [306, 105],
        4,
        if sample.gate_v > 3. { MINT } else { GRID },
        true,
    );
    wire(
        &mut c,
        &[[310, 80], [330, 60], [374, 60], [394, 80], [502, 80]],
        AMBER,
    );
    c.rect([348, 52], [382, 68], [235, 204, 161, 255], true);
    for (x, ink) in [(353, SOCKET), (361, RED), (368, SOCKET), (377, AMBER)] {
        c.rect([x, 52], [x + 2, 68], ink, true);
    }
    wire(
        &mut c,
        &[[502, 130], [433, 130], [418, 144], [390, 144]],
        METAL,
    );
    let end = if s.jumper { [334, 171] } else { [334, 130] };
    wire(
        &mut c,
        &[[390, 144], [378, 118], [350, 118], end],
        [255, 219, 79, 255],
    );
    c.disc([334, 171], 8, if s.jumper { PAPER } else { RED }, false);
    c.disc([534, 104], 56, SOCKET, true);
    c.disc([534, 104], 52, METAL, true);
    c.disc([534, 104], 48, NIGHT, true);
    for radius in (1..=43).rev() {
        let f = sample.brightness.sqrt();
        let light = (1. - radius as f64 / 43.) * f;
        c.disc(
            [534, 104],
            radius,
            [
                (52. + 165. * f + 100. * light).min(255.) as u8,
                (64. + 65. * f + 170. * light).min(255.) as u8,
                (71. + 140. * light) as u8,
                255,
            ],
            true,
        );
    }
    c.disc(
        [520, 89],
        8,
        if sample.brightness > 0. { PAPER } else { METAL },
        true,
    );
    silk(
        &mut c,
        [521, 172],
        "D1",
        if sample.brightness > 0. { AMBER } else { METAL },
    );
    c.rect([12, 207], [599, 337], SOCKET, true);
    for x in (18..=594).step_by(32) {
        c.line([x, 212], [x, 331], GRID);
    }
    for y in (216..333).step_by(23) {
        c.line([18, y], [594, y], GRID);
    }
    let x = |n: usize| 18 + ((n + 1) * 32 / 10) as i64;
    for (channel, color) in [(0, MINT), (1, AMBER)] {
        let mut prev = [18, 331];
        for (n, r) in trace.iter().enumerate() {
            let v = if channel == 0 {
                r.gate_v / 5.
            } else {
                r.amps * 10.
            };
            let p = [x(n), 331 - (v.clamp(0., 1.) * 115.) as i64];
            stroke(&mut c, prev, p, 1, color);
            if n == i {
                c.disc(p, 4, color, true);
            }
            prev = p;
        }
    }
    c.line([x(i), 210], [x(i), 334], PAPER);
    c.done()
}

pub(super) fn board(s: Setup, doc: &Document) -> Arc<[u8]> {
    let mut c = background();
    let d = doc.design();
    let fit = Fit::new(d.board.min, d.board.max, [558., 288.], [306, 174], false);
    let lo = fit.at(d.board.min);
    let hi = fit.at(d.board.max);
    c.rect(lo, hi, [15, 69, 69, 255], true);
    c.rect(lo, hi, [100, 174, 157, 255], false);
    for x in 1..30 {
        for y in 1..14 {
            let [u, v] = fit.at([x * 1_000_000, y * 1_000_000]);
            c.plot(u, v, METAL);
        }
    }
    for (&id, copper) in &d.board.copper {
        let a = fit.at(copper.at);
        match copper.shape {
            Shape::Track { end, width, side } => {
                let ink = if id == 100 {
                    RED
                } else if side == Side::Top {
                    AMBER
                } else {
                    MINT
                };
                stroke(&mut c, a, fit.at(end), fit.length(width) / 2, ink);
            }
            Shape::Via { diameter, drill } => {
                c.disc(a, fit.length(diameter) / 2, AMBER, true);
                c.disc(a, fit.length(drill) / 2, NIGHT, true);
            }
            Shape::Region { .. } => {}
        }
    }
    for (&instance, part) in &d.instances {
        let mut pins = Vec::new();
        for &terminal in d.parts[&part.part].terminals.keys() {
            let Some(pin) = d.select(Pin { instance, terminal }) else {
                continue;
            };
            let p = fit.at(pin.board_at);
            pins.push(p);
            let color = if instance == 3 && s.reversed && matches!(terminal, 1 | 3) {
                RED
            } else if pin.net == Some(B43_DRIVE) {
                PAPER
            } else {
                AMBER
            };
            c.disc(p, 12, NIGHT, true);
            c.disc(p, 10, color, true);
            c.disc(p, 5, SOCKET, true);
            if instance == 3 {
                silk(&mut c, [p[0] + 17, p[1] + 7], pin.footprint_pad, color);
            }
        }
        if let (Some(&[x, y]), Some(&[_, last])) = (pins.first(), pins.last()) {
            let color = if instance == 3 && s.reversed {
                RED
            } else {
                PAPER
            };
            c.rect([x - 16, y - 16], [x + 16, last + 16], color, false);
            silk(&mut c, [x - 8, y - 31], &part.label, color);
        }
    }
    silk(
        &mut c,
        [lo[0] + 14, hi[1] - 22],
        &format!("B43   REV {}", doc.revision()),
        PAPER,
    );
    silk(&mut c, [lo[0] + 340, hi[1] - 46], "DRIVE", MINT);
    c.done()
}

pub(super) fn rover(path: &[Frame], i: usize, brake: usize) -> Arc<[u8]> {
    let mut c = background();
    let mut lo = [0.0f64; 2];
    let mut hi = lo;
    for f in path {
        for [x, y] in [f.pose.at_m, f.ideal.at_m] {
            lo = [lo[0].min(x), lo[1].min(y)];
            hi = [hi[0].max(x), hi[1].max(y)];
        }
    }
    let scale = (500. / (hi[0] - lo[0]).max(0.1))
        .min(230. / (hi[1] - lo[1]).max(0.1))
        .min(520.);
    let map = |[x, y]: [f64; 2]| {
        [
            306 + ((x - (lo[0] + hi[0]) / 2.) * scale).round() as i64,
            174 - ((y - (lo[1] + hi[1]) / 2.) * scale).round() as i64,
        ]
    };
    let [ox, oy] = map([0., 0.]);
    let grid = (scale * 0.25).round().max(1.) as usize;
    for x in (ox.rem_euclid(grid as i64)..612).step_by(grid) {
        c.line([x, 0], [x, 347], GRID);
    }
    for y in (oy.rem_euclid(grid as i64)..348).step_by(grid) {
        c.line([0, y], [611, y], GRID);
    }
    for (tick, p) in path.windows(2).enumerate() {
        c.line(map(p[0].ideal.at_m), map(p[1].ideal.at_m), METAL);
        stroke(
            &mut c,
            map(p[0].pose.at_m),
            map(p[1].pose.at_m),
            2,
            if tick < i { MINT } else { [46, 110, 113, 255] },
        );
    }
    for (tick, ink) in [(0, PAPER), (100, BLUE), (brake, AMBER)] {
        c.disc(map(path[tick].pose.at_m), 7, ink, false);
    }
    let f = path[i];
    let [x, y] = map(f.pose.at_m);
    let (sin, cos) = f.pose.heading_rad.sin_cos();
    let point = |a: f64, b: f64| {
        [
            x + (a * cos - b * sin).round() as i64,
            y - (a * sin + b * cos).round() as i64,
        ]
    };
    c.disc([x, y], 26, SOCKET, true);
    c.disc([x, y], 25, [29, 115, 113, 255], true);
    c.disc([x, y], 25, MINT, false);
    for side in [-1., 1.] {
        let b = side * 24.;
        stroke(&mut c, point(-13., b), point(13., b), 7, SOCKET);
        for a in (-12..=12).step_by(4) {
            c.line(point(a as f64, b - 5.), point(a as f64, b + 5.), METAL);
        }
        c.disc(
            point(18., side * 10.),
            4,
            if f.braking { AMBER } else { PAPER },
            true,
        );
    }
    for side in [-1., 1.] {
        stroke(&mut c, point(-7., side * 8.), point(6., 0.), 2, PAPER);
    }
    c.done()
}

pub(super) fn cover(cover: &super::cover::Cover) -> Arc<[u8]> {
    let mut c = background();
    let centre = cover.span / 2.;
    let translate = |[x, z]: [f64; 2]| {
        [
            306 + ((x - centre) * 10.).round() as i64,
            175 - (z * 10.).round() as i64,
        ]
    };
    let color = if cover.check().is_ok() { AMBER } else { RED };
    c.rect([48, 175], [564, 178], METAL, true);
    for x in [2., cover.span - 2.] {
        c.rect(
            translate([x - 1., 0.]),
            translate([x + 1., 1.4]),
            METAL,
            true,
        );
    }
    c.rect(
        translate([0., 1.4]),
        translate([cover.span, 3.]),
        [42, 125, 103, 255],
        true,
    );
    c.line(translate([0., 3.]), translate([cover.span, 3.]), MINT);
    for (x, z) in [(5., 5.), (10., 5.5), (15., 4.5), (20., 5.)] {
        c.rect(
            translate([x - 1.5, 3.]),
            translate([x + 1.5, z]),
            GRID,
            true,
        );
        c.rect(
            translate([x - 1.5, 3.]),
            translate([x + 1.5, z]),
            METAL,
            false,
        );
    }
    for line in cover.section.windows(2) {
        stroke(&mut c, translate(line[0]), translate(line[1]), 5, MINT);
    }
    let x = cover.socket;
    c.rect(
        translate([x - 2., 3.]),
        translate([x + 2., 8.]),
        color,
        true,
    );
    let [u, v] = translate([x, 6.]);
    silk(&mut c, [u - 8, v - 5], "J2", SOCKET);
    for y in [8., 8. + cover.gap] {
        c.line(translate([x + 2., y]), translate([x + 4., y]), PAPER);
    }
    c.line(
        translate([x + 3., 8.]),
        translate([x + 3., 8. + cover.gap]),
        color,
    );
    let flat = &cover.flat;
    let scale = 7.;
    let project = |x: f64| 306 + ((x - flat.length / 2.) * scale).round() as i64;
    let left = project(0.);
    let right = project(flat.length);
    let low = 269 - (flat.stock.width * scale / 2.) as i64;
    let high = 538 - low;
    c.rect([left, low], [right, high], GRID, true);
    c.rect([left, low], [right, high], PAPER, false);
    for bend in &flat.bends {
        let x = project(bend.station);
        let half = (scale
            * (bend.bend.inside_radius + flat.stock.k * flat.stock.thickness)
            * std::f64::consts::FRAC_PI_4)
            .round() as i64;
        c.rect(
            [x - half, low + 1],
            [x + half, high - 1],
            [82, 83, 68, 255],
            true,
        );
        for y in (low..high).step_by(10) {
            c.line([x, y], [x, y + 5], AMBER);
        }
    }
    silk(&mut c, [294, 264], "B43", PAPER);
    c.done()
}
