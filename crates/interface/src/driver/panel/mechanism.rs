use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_dynamics::{aggregate::project, world::mechanism::Mechanism};
use std::{cell::RefCell, rc::Rc};
#[derive(Default)]
pub struct Bench {
    a: Mechanism,
    status: String,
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
    match s.a.comparison() {
        Ok(details) => look::paragraph(w, body, look::BODY, look::INK, &details),
        Err(e) => look::paragraph(w, body, look::BODY, look::INK, e),
    };
    if !s.status.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, &s.status);
    }
    let row = look::wrap_row(w, body);
    for label in [
        "Sample 250 ms",
        "Touch first disc",
        "Toggle joint lock",
        "Restart mechanism",
    ] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            let mut s = b.borrow_mut();
            let result = match label {
                "Sample 250 ms" => (0..30).try_for_each(|_| s.a.step(1, false)),
                "Touch first disc" => s.a.step(1, true),
                "Toggle joint lock" => s.a.toggle(),
                _ => {
                    *s = Bench::default();
                    Ok(())
                }
            };
            s.status = result.err().unwrap_or("").into();
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
}
