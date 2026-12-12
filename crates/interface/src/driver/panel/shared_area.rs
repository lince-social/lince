use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_dynamics::shared_view::{Grant, Host, Request, Viewer};
use std::{cell::RefCell, rc::Rc};
pub struct Bench {
    host: Option<Host>,
    viewer: Viewer,
    online: bool,
    request: Option<Request>,
    seq: u64,
    status: String,
}
impl Default for Bench {
    fn default() -> Self {
        Self {
            host: None,
            viewer: Viewer::default(),
            online: true,
            request: None,
            seq: 0,
            status: String::new(),
        }
    }
}
impl Bench {
    fn action(&mut self, a: &str) {
        let host = self.host.get_or_insert_with(|| {
            let mut h = Host::new(1);
            h.admit(1, Grant::Interact).unwrap();
            h
        });
        let obs = match a {
            "Toggle connection" => {
                self.online = !self.online;
                if !self.online {
                    return;
                }
                host.observe(1)
            }
            "Renew host epoch" => {
                if host.renew_epoch().is_err() {
                    return;
                }
                self.seq = 0;
                if !self.online {
                    return;
                }
                host.observe(1)
            }
            "Retry last input" if self.online => {
                let Some(r) = self.request else { return };
                host.input(1, r)
            }
            "Cross Area" if self.online => {
                let Some(c) = self.viewer.cached() else {
                    return;
                };
                let r = Request {
                    epoch: c.epoch,
                    sequence: self.seq + 1,
                    inside: !c.inside,
                };
                self.request = Some(r);
                let o = host.input(1, r);
                if o.is_ok() {
                    self.seq += 1;
                }
                o
            }
            "Sync" => host.observe(1),
            _ => return,
        };
        match obs {
            Ok(o) => {
                self.viewer.receive(o);
                self.status.clear();
            }
            Err(e) => self.status = format!("Refused {e:?}"),
        }
    }
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    if b.borrow().host.is_none() {
        b.borrow_mut().action("Sync");
    }
    let s = b.borrow();
    look::label(w, body, look::TITLE, look::INK, "Shared Area");
    look::label(
        w,
        body,
        look::BODY,
        look::INK,
        if s.online {
            "Connected to host"
        } else {
            "Offline · cached observation"
        },
    );
    if let Some(o) = s.viewer.cached() {
        look::label(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "{} · epoch {} · {} ns · actions {}",
                if o.inside { "Inside" } else { "Outside" },
                o.epoch,
                o.ns,
                o.actions
            ),
        );
    }
    if !s.status.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, &s.status);
    }
    let row = look::wrap_row(w, body);
    for a in [
        "Cross Area",
        "Toggle connection",
        "Retry last input",
        "Renew host epoch",
    ] {
        let b = b.clone();
        look::button(w, row, a, move |w| {
            b.borrow_mut().action(a);
            let n = w.get(changed);
            w.set(changed, n + 1);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_keeps_the_observation_and_refuses_the_old_input() {
        let mut b = Bench::default();
        b.action("Sync");
        b.action("Cross Area");
        let crossed = b.viewer.cached().unwrap();
        assert_eq!(
            (crossed.epoch, crossed.actions, crossed.inside),
            (1, 1, true)
        );
        b.action("Retry last input");
        assert!(b.status.is_empty());
        assert_eq!(b.viewer.cached(), Some(crossed));
        b.action("Toggle connection");
        b.action("Renew host epoch");
        assert!(!b.online);
        assert_eq!(b.viewer.cached(), Some(crossed));
        b.action("Toggle connection");
        let restored = b.viewer.cached().unwrap();
        assert!(b.online);
        assert_eq!(
            (restored.epoch, restored.actions, restored.inside),
            (2, 1, true)
        );
        b.action("Retry last input");
        assert_eq!(b.status, "Refused Epoch");
        assert_eq!(b.viewer.cached(), Some(restored));
        assert_eq!(b.host.as_ref().unwrap().observe(1).unwrap(), restored);
    }
}
