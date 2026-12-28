use super::game::{Face, Phase};
use lince_content::world::Stroke;
use lince_controls::look::{DANGER, INK, SURFACE, mixed, token};
use lince_controls::theme::Token;
use std::rc::Rc;

const WEIGHT: f32 = 1.65;
pub(super) const MUTED: u32 = mixed(Token::Surface, Token::Ink, 10);

struct Icon {
    lines: Vec<Stroke>,
    scale: f32,
    ink: u32,
}

impl Icon {
    fn new(side: f32, ink: u32) -> Self {
        Self {
            lines: Vec::new(),
            scale: side / 24.,
            ink,
        }
    }

    fn line(&mut self, a: [f32; 2], b: [f32; 2]) {
        self.lines.push(Stroke {
            a: a.map(|v| v * self.scale),
            b: b.map(|v| v * self.scale),
            width: WEIGHT * self.scale,
            colour: self.ink,
        });
    }

    fn ring(&mut self, [x, y]: [f32; 2], radius: f32, fill: u32) {
        for (r, colour) in [
            (radius + WEIGHT / 2., self.ink),
            (radius - WEIGHT / 2., fill),
        ] {
            self.lines.push(Stroke {
                a: [(x - 0.05) * self.scale, y * self.scale],
                b: [(x + 0.05) * self.scale, y * self.scale],
                width: 2. * r * self.scale,
                colour,
            });
        }
    }

    fn arc(&mut self, centre: [f32; 2], radius: f32, start: f32, end: f32) {
        let point = |degrees: f32| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            [centre[0] + radius * cos, centre[1] + radius * sin]
        };
        let mut a = point(start);
        for i in 1..=24 {
            let b = point(start + (end - start) * i as f32 / 24.);
            self.line(a, b);
            a = b;
        }
    }
}

pub(super) fn mine(side: f32, ink: u32, fill: u32) -> Rc<[Stroke]> {
    let mut icon = Icon::new(side, ink);
    icon.ring([10.5, 14.], 7., fill);
    icon.line([12.5, 5.5], [17., 8.]);
    icon.line([14.75, 6.75], [16.5, 3.5]);
    icon.line([16.5, 3.5], [18., 3.]);
    icon.line([18., 3.], [21., 4.]);
    icon.lines.into()
}

pub(super) fn tile(face: Face, side: f32, fill: u32) -> Rc<[Stroke]> {
    let mut icon = Icon::new(side, mixed(Token::Warning, Token::Ink, 8));
    match face {
        Face::Flag | Face::WrongFlag => {
            icon.line([7., 21.], [7., 3.]);
            icon.line([7., 3.], [19., 8.]);
            icon.line([19., 8.], [7., 13.]);
            if face == Face::WrongFlag {
                icon.ink = DANGER;
                icon.line([4., 20.], [20., 4.]);
            }
        }
        Face::Mine => return mine(side, mixed(Token::Error, Token::Ink, 7), fill),
        Face::Detonated => return mine(side, INK, fill),
        _ => {}
    }
    icon.lines.into()
}

pub(super) fn clock(side: f32) -> Rc<[Stroke]> {
    let mut icon = Icon::new(side, MUTED);
    icon.ring([12., 12.], 9., SURFACE);
    icon.line([12., 6.5], [12., 12.]);
    icon.line([12., 12.], [16., 14.]);
    icon.lines.into()
}

pub(super) fn bulb(side: f32) -> Rc<[Stroke]> {
    let mut icon = Icon::new(side, MUTED);
    icon.arc([12., 8.5], 6.5, 135., 405.);
    for s in [-1., 1.] {
        icon.line([12. + s * 4.6, 13.1], [12. + s * 2.5, 17.]);
    }
    icon.line([9.5, 17.], [14.5, 17.]);
    icon.line([10.5, 21.], [13.5, 21.]);
    icon.lines.into()
}

pub(super) fn cat(side: f32, phase: Phase) -> Rc<[Stroke]> {
    let ink = match phase {
        Phase::Won(_) => token(Token::ClockEvent),
        Phase::Lost(..) => DANGER,
        _ => MUTED,
    };
    let mut icon = Icon::new(side, ink);
    icon.arc([12., 12.], 9., 0., 180.);
    icon.line([8.5, 6.], [15.5, 6.]);
    for s in [-1., 1.] {
        let ear = [12. + s * 8.7, 2.5];
        icon.line([12. + s * 9., 12.], ear);
        icon.line(ear, [12. + s * 3.5, 6.]);
        icon.line([12. + s * 6.5, 13.5], [12. + s * 11., 12.5]);
        icon.line([12. + s * 6., 15.5], [12. + s * 10.5, 17.]);
        let x = 12. + s * 4.;
        match phase {
            Phase::Won(_) => {
                icon.line([x - 1.5, 11.5], [x, 10.]);
                icon.line([x, 10.], [x + 1.5, 11.5]);
            }
            Phase::Lost(..) => icon.line([x - s * 1.4, 10.], [x + s * 1.4, 11.5]),
            _ => icon.line([x, 10.], [x, 11.5]),
        }
    }
    icon.line([11.5, 13.], [12.5, 13.]);
    match phase {
        Phase::Won(_) => icon.arc([12., 14.], 3., 25., 155.),
        Phase::Lost(..) => icon.arc([12., 18.5], 3., 205., 335.),
        _ => icon.line([10., 16.], [14., 16.]),
    }
    icon.lines.into()
}
