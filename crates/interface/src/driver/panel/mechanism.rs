use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_dynamics::aggregate::{self, Assembly, project};
use std::{cell::RefCell, rc::Rc};
pub struct Bench {
    a: Assembly,
    quiet: bool,
    status: String,
}
impl Default for Bench {
    fn default() -> Self {
        Self {
            a: aggregate::fixture(),
            quiet: true,
            status: String::new(),
        }
    }
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    let s = b.borrow();
    let links = s.a.members();
    look::label(
        w,
        body,
        look::TITLE,
        look::INK,
        if s.a.frozen() {
            "Aggregate · one body"
        } else {
            "Detailed · two bodies"
        },
    );
    if let Ok(r) = project(&links) {
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "Mass {} kg · inertia {:.4} kg m² · spin {:.4} rad/s · centre {:?}",
                r.kg, r.inertia, r.spin, r.xy
            ),
        );
    }
    for l in &links {
        look::label(
            w,
            body,
            look::BODY,
            look::INK,
            &format!("Disc {} · centre {:.3}, {:.3} m", l.id, l.xy[0], l.xy[1]),
        );
    }
    if !s.status.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, &s.status);
    }
    let row = look::wrap_row(w, body);
    for label in ["Sample 250 ms", "Touch first disc", "Toggle joint lock"] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            let mut s = b.borrow_mut();
            let locked = s.quiet;
            let result = match label {
                "Sample 250 ms" => {
                    if s.a.frozen() {
                        s.a.advance_free(0.25)
                    } else {
                        s.a.sample(1, 0.25, locked, 0.).map(|_| ())
                    }
                }
                "Touch first disc" => {
                    let p = s.a.members()[0].xy;
                    s.a.contact(p);
                    Ok(())
                }
                _ => {
                    s.quiet = !locked;
                    s.a.sample(1, 0.001, !locked, 0.).map(|_| ())
                }
            };
            s.status = result.err().unwrap_or("").into();
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
}
