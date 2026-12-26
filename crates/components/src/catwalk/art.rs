use super::game::{Face, Phase};
use lince_content::world::Stroke;
use lince_controls::look::{DANGER, INK, SURFACE, WARNING, mixed, token};
use lince_controls::theme::Token;
use std::rc::Rc;

#[derive(Default)]
struct Drawing(Vec<Stroke>);

impl Drawing {
    fn line(&mut self, a: [f32; 2], b: [f32; 2], width: f32, colour: u32) {
        self.0.push(Stroke {
            a,
            b,
            width,
            colour,
        });
    }

    fn dot(&mut self, x: f32, y: f32, diameter: f32, colour: u32) {
        self.line([x - 0.05, y], [x + 0.05, y], diameter, colour);
    }

    fn sized(mut self, side: f32) -> Rc<[Stroke]> {
        let scale = side / 32.;
        for s in &mut self.0 {
            s.a = s.a.map(|v| v * scale);
            s.b = s.b.map(|v| v * scale);
            s.width *= scale;
        }
        self.0.into()
    }
}

pub(super) fn mine(side: f32, ink: u32, shine: u32) -> Rc<[Stroke]> {
    let mut d = Drawing::default();
    d.line([17., 13.], [21., 7.], 2.2, ink);
    d.line([16.5, 9.], [21.5, 12.], 3.5, ink);
    d.dot(14., 18., 17., ink);
    d.line([10., 16.], [12., 14.], 2.3, shine);
    d.line([23., 3.5], [24., 9.5], 2., WARNING);
    d.line([20.5, 7.], [26.5, 6.], 2., WARNING);
    d.sized(side)
}

pub(super) fn tile(face: Face, hot: bool, side: f32) -> Rc<[Stroke]> {
    let mut d = Drawing::default();
    match face {
        Face::Covered if hot => {
            let ink = mixed(Token::Accent, Token::Ink, 12);
            for x in [10., 22.] {
                d.dot(x, 14., 3.6, ink);
            }
            for x in [13.5, 18.5] {
                d.line([x, 10.], [x, 11.], 3.6, ink);
                d.line([16., 18.], [x, 20.], 5.8, ink);
            }
        }
        Face::Flag | Face::WrongFlag => {
            let cloth = if face == Face::Flag { WARNING } else { INK };
            d.line([10., 25.], [19., 25.], 2.5, INK);
            d.line([13., 7.], [13., 24.], 2., INK);
            d.line([13., 7.], [13., 16.], 2., cloth);
            d.line([14., 8.], [24., 12.], 3., cloth);
            d.line([14., 15.], [24., 12.], 3., cloth);
            d.line([14., 11.5], [19., 11.5], 5., cloth);
            if face == Face::WrongFlag {
                d.line([6., 26.], [26., 6.], 3., DANGER);
            }
        }
        Face::Mine => return mine(side, DANGER, SURFACE),
        Face::Detonated => return mine(side, SURFACE, DANGER),
        _ => {}
    }
    d.sized(side)
}

pub(super) fn cat(side: f32, phase: Phase, gaze: f32) -> Rc<[Stroke]> {
    let mut d = Drawing::default();
    let fur = match phase {
        Phase::Won(_) => token(Token::ClockEvent),
        Phase::Lost(..) => DANGER,
        _ => mixed(Token::Accent, Token::Ink, 8),
    };
    for s in [-1., 1.] {
        let x = 16. + s * 9.;
        d.line([x, 6.], [x, 15.], 5., fur);
        d.line([x, 6.], [16. + s * 3., 12.], 5., fur);
        d.line([x, 8.], [x - s * 3., 14.], 2.5, SURFACE);
        d.line([x, 19.], [16. + s * 15., 17.], 1.6, fur);
        d.line([x, 21.], [16. + s * 15., 22.], 1.6, fur);
    }
    d.line([12.5, 18.], [19.5, 18.], 19., fur);
    for x in [10.5, 21.5] {
        match phase {
            Phase::Won(_) => {
                d.line([x - 2., 18.], [x, 15.5], 1.8, SURFACE);
                d.line([x + 2., 18.], [x, 15.5], 1.8, SURFACE);
            }
            Phase::Lost(..) => {
                d.line([x - 1.5, 15.], [x + 1.5, 18.], 1.8, SURFACE);
                d.line([x + 1.5, 15.], [x - 1.5, 18.], 1.8, SURFACE);
            }
            _ => d.line([x + gaze, 15.5], [x + gaze, 18.], 2.7, SURFACE),
        }
    }
    d.line([15., 19.], [17., 19.], 2., SURFACE);
    for s in [-1., 1.] {
        let lip = [16. + 1.7 * s, 22.];
        d.line([16., 20.], lip, 1.6, SURFACE);
        d.line(lip, [16. + 3.2 * s, 21.], 1.6, SURFACE);
    }
    d.sized(side)
}

pub(super) fn clock(side: f32) -> Rc<[Stroke]> {
    let mut d = Drawing::default();
    let ink = mixed(Token::Accent, Token::Ink, 7);
    d.dot(16., 16., 25., ink);
    d.dot(16., 16., 20., SURFACE);
    d.line([16., 9.5], [16., 16.], 2.5, ink);
    d.line([16., 16.], [21., 19.], 2.5, ink);
    d.sized(side)
}

pub(super) fn bulb(side: f32) -> Rc<[Stroke]> {
    let mut d = Drawing::default();
    d.dot(16., 12., 17., WARNING);
    d.line([13., 21.], [19., 21.], 4., WARNING);
    d.line([14., 27.], [18., 27.], 2.7, WARNING);
    d.line([12., 11.], [14., 9.], 2.5, SURFACE);
    d.sized(side)
}

pub(super) fn reset(side: f32, fill: u32) -> Rc<[Stroke]> {
    let mut d = Drawing::default();
    d.dot(16., 16., 24., INK);
    d.dot(16., 16., 18.5, fill);
    d.line([4., 12.], [4., 18.], 6., fill);
    d.line([5., 5.], [5., 12.], 2.8, INK);
    d.line([5., 12.], [12., 12.], 2.8, INK);
    d.sized(side)
}
