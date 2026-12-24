use super::*;
use lince_content::image::{ImageFit, ImageKey};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{LayoutStyle, Sizing, Visual},
};
use lince_controls::look;
#[derive(Clone, Copy)]
struct Controls {
    owner: Pid,
    status: Signal<Arc<str>>,
    projection: Signal<Arc<str>>,
    image: Signal<Option<ImageKey>>,
    descriptor: Signal<Arc<str>>,
    config: NodeIdx,
    busy: Signal<bool>,
}
impl Controls {
    fn send(self, w: &mut World, op: Op) {
        if w.peek(self.busy) == Some(true) {
            return;
        }
        let Some(tx) = w.ext::<Service>() else { return };
        let load = matches!(op, Op::Show | Op::Watch(_) | Op::Configure(_));
        let poster = w.poster();
        let reply = Box::new(move |result| {
            poster.post(move |w: &mut World| {
                if !w.rt.signal_alive(self.status.id) {
                    return;
                }
                w.set(self.busy, false);
                match result {
                    Ok(Answer {
                        status,
                        workspace,
                        configuration,
                        descriptor,
                        ..
                    }) => {
                        w.set(
                            self.status,
                            format!("Workspace {workspace} · {status}").into(),
                        );
                        if load {
                            w.set_field_text(self.config, &configuration);
                        }
                        if let Some(d) = descriptor {
                            w.set(self.descriptor, d.into());
                        }
                    }
                    Err(e) => w.set(self.status, Arc::<str>::from(e)),
                }
            })
        });
        let job = Request {
            owner: self.owner,
            op,
            reply: Box::new(move |value| {
                reply(value);
            }),
        };
        if tx.0.try_send(topology::Job::Physical(job)).is_ok() {
            w.set(self.busy, true);
        } else {
            w.set(self.status, "Physical workspace worker unavailable.".into());
        }
    }
}
fn input(w: &mut World, parent: NodeIdx, label: &str, default: &str) -> NodeIdx {
    look::label(w, parent, look::SMALL, look::MUTED, label);
    let field = look::input(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        label,
        default,
        65536,
    );
    // A generic control review covers only its own row. A delegated edit to a
    // selector must not redirect a later manual capture or provider request.
    w.part_key(field, "geist-authority");
    field
}
pub(super) fn open(w: &mut World, parent: NodeIdx, owner: Pid) {
    let body = w.node(
        parent,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(6.)
            .pad(8.)
            .scroll_y(),
        Visual {
            fill: look::PANEL,
            ..Visual::NONE
        },
    );
    look::label(w, body, look::TITLE, look::INK, "Physical Workspace");
    let config = input(w, body, "Calibration JSON", "");
    if let Some(field) = w.fields.get_mut(&config) {
        field.field.multiline = true;
    }
    let p = Controls {
        owner,
        status: w.signal("".into()),
        projection: w.signal("".into()),
        image: w.signal(None),
        descriptor: w.signal("".into()),
        config,
        busy: w.signal(false),
    };
    // The status includes private request IDs and replies.
    let status = look::status(w, body, "Installation", move |w| w.get(p.status));
    w.part_key(status, "geist-authority");
    let row = look::row(w, body, 4.);
    look::button(w, row, "Refresh", move |w| p.send(w, Op::Show));
    let register = look::button(w, row, "Register calibration", move |w| {
        let v = look::field_text(w, config);
        p.send(w, Op::Configure(v));
    });
    w.part_key(register, "geist-authority");
    let dev = input(w, body, "Device ID", "");
    let surf = input(w, body, "Surface ID", "");
    for (label, action) in [
        ("Connect", 0),
        ("Disconnect", 1),
        ("Enable capture", 2),
        ("Disable capture", 3),
    ] {
        let button = look::button(w, body, label, move |w| {
            let d = look::field_text(w, dev);
            p.send(
                w,
                match action {
                    0 => Op::Connect(d),
                    1 => Op::Disconnect(d),
                    2 => Op::Capture(d, true),
                    _ => Op::Capture(d, false),
                },
            );
        });
        if matches!(action, 0 | 2) {
            w.part_key(button, "geist-authority");
        }
    }
    look::paragraph(w, body, look::SMALL, look::MUTED,
        "Only capture-enabled Sands can be assigned. Allowing capture also permits screen sharing. Making a Sand private closes affected outputs.");
    for (name,on) in [("Allow selected Sands in captures",true),("Keep selected Sands private",false)] {
        let button = look::button(w, body, name, move |w| p.send(w,Op::ShareSelection(on)));
        w.part_key(button, "geist-authority");
    }
    let assign = look::button(w, body, "Assign selected placements", move |w| {
        let s = look::field_text(w, surf);
        p.send(w, Op::Bind(s));
    });
    w.part_key(assign, "geist-authority");
    look::paragraph(w, body, look::SMALL, look::MUTED,
        "Use measured surface corners in Calibration JSON. In Ailuros, verify the camera pose and confirm the stationary assembly. Connect both devices here. Check at least three other targets near the centre and edges. Enter one row per target, separated by a newline or semicolon.");
    let checks = input(w, body, "Surface x y mm, projector x y px, camera x y px", "");
    if let Some(field) = w.fields.get_mut(&checks) { field.field.multiline = true; }
    let limits = input(w, body, "Allowed errors in px and mm", "");
    let measure = look::button(w,body,"Check working surface",move |w| {
        let Some(desk) = w.ext::<stationary::Desk>() else {
            return w.set(p.status, "Confirm the stationary assembly in Ailuros first.".into());
        };
        if w.peek(p.busy) == Some(true) {return;}
        let id = look::field_text(w,surf);
        let rows = look::field_text(w,checks);
        let tolerance = look::field_text(w,limits);
        p.send(w, Op::Measure(desk.0.clone(), id, rows, tolerance));
        w.set_field_text(checks, "");
    });
    w.part_key(measure, "geist-authority");
    look::button(w, body, "End stationary registration", move |w| {
        if let Some(desk) = w.ext::<stationary::Desk>() { desk.0.stop(); }
        p.send(w, Op::Travel);
    });
    let pattern = look::button(w, body, "Preview calibration pattern", move |w| {
        let surface = look::field_text(w, surf);
        p.send(w, Op::Calibration(surface));
    });
    w.part_key(pattern, "geist-authority");
    for (label, pattern) in [
        ("Open projector output", false),
        ("Calibrate projector output", true),
    ] {
        let output = look::button(w, body, label, move |w| {
            let id = look::field_text(w, surf);
            p.send(w, Op::Output(id, pattern));
        });
        w.part_key(output, "geist-authority");
    }
    look::button(w, body, "Close projector output", move |w| {
        let id = look::field_text(w, surf);
        p.send(w, Op::CloseOutput(id));
    });
    let index = input(w, body, "Camera index", "0");
    let capture = look::button(w, body, "Capture one frame", move |w| {
        let surface = look::field_text(w, surf);
        match look::field_text(w, index).parse() {
            Ok(i) => p.send(w, Op::Sample(surface, i)),
            Err(_) => w.set(p.status, "Enter a camera index.".into()),
        }
    });
    w.part_key(capture, "geist-authority");
    let start = look::button(w, body, "Start local hardware adapter", move |w| {
        let Some(service) = w.ext::<Service>() else {
            return;
        };
        let s = look::field_text(w, surf);
        p.send(w, Op::StartAdapter(s, service.0.clone()));
    });
    w.part_key(start, "geist-authority");
    // The descriptor contains the private token for the active adapter.
    let copy = look::button(w, body, "Copy adapter descriptor", move |w| {
        if let Some(s) = w.peek(p.descriptor).filter(|s| !s.is_empty()) {
            w.copy_text(&s);
        }
    });
    w.part_key(copy, "geist-authority");
    look::button(w, body, "Stop adapters", move |w| {
        w.set(p.descriptor, "".into());
        p.send(w, Op::StopAdapter);
    });
    let row = look::row(w, body, 4.);
    let show = look::button(w, row, "Show assigned surface preview", move |w| {
        p.send(w, Op::Blank(false))
    });
    w.part_key(show, "geist-authority");
    look::button(w, row, "Blank surfaces", move |w| {
        p.send(w, Op::Blank(true))
    });
    let preview = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).h(Sizing::Fit),
        Visual::NONE,
    );
    w.part_key(preview, "geist-authority");
    w.effect(move |w| {
        if let Some(key) = w.get(p.image) {
            w.image(
                preview,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fixed(240.)),
                Visual::NONE,
                key,
                ImageFit::Contain,
            );
        }
    });
    let corners = look::status(w, body, "Projected corners", move |w| w.get(p.projection));
    w.part_key(corners, "geist-authority");
    let thread = input(w, body, "Fiote conversation UID", "");
    let prompt = input(w, body, "Request", "");
    for (name, frame) in [("Ask Fiote", false), ("Ask with captured frame", true)] {
        let ask = look::button(w, body, name, move |w| {
            let surface = look::field_text(w, surf);
            let thread = look::field_text(w, thread);
            let prompt = look::field_text(w, prompt);
            p.send(
                w,
                Op::Ask {
                    surface,
                    thread,
                    prompt,
                    frame,
                },
            );
        });
        w.part_key(ask, "geist-authority");
    }
    let id = input(w, body, "Physical request ID", "");
    for (label, cancel) in [("Cancel request", true), ("Dismiss result", false)] {
        look::button(w, body, label, move |w| {
            let id = look::field_text(w, id);
            p.send(
                w,
                if cancel {
                    Op::Cancel(id)
                } else {
                    Op::Dismiss(id)
                },
            );
        });
    }
    let undo = look::button(w, body, "Undo last physical edit", move |w| {
        p.send(w, Op::Undo)
    });
    w.part_key(undo, "geist-authority");
    if let Some(service) = w.ext::<Service>() {
        w.on_cleanup(move |_| {
            let _ = service.0.try_send(topology::Job::Physical(Request {
                owner,
                op: Op::Close,
                reply: Box::new(|_| {}),
            }));
        });
    }
    let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let lease = alive.clone();
    w.on_cleanup(move |_| lease.store(false, std::sync::atomic::Ordering::Release));
    let poster = w.poster();
    let changed = Box::new(move |frame: Option<Arc<[u8]>>, caption: String| {
        poster.post(move |w| {
            if w.rt.signal_alive(p.image.id) {
                let key = frame.map(|bytes| w.image_from_bytes(bytes));
                w.set(p.image, key);
                w.set(p.projection, caption.into());
            }
        })
    });
    p.send(
        w,
        Op::Watch(calibration::Watch {
            alive,
            changed,
            previous: None,
        }),
    );
}
