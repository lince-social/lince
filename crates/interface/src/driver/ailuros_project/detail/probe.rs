//! Inspection requests on a lamp are passive. Only the explicit start,
//! run or pin override actions may give the copy an electrical solver.
use super::super::{Castle, lamps::Lamps};
use super::{BEHAVIOR, Consumer, Detail, Policy, request_id};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use std::{rc::Rc, sync::Arc};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Probe {
    Current,
    Timing,
}

impl Probe {
    pub(super) fn id(self, i: usize) -> String {
        match self {
            Self::Current => request_id(i),
            Self::Timing => format!("copy {} timing probe", i + 1),
        }
    }
    fn output(self) -> &'static str {
        match self {
            Self::Current => "internal current",
            Self::Timing => "SENSE voltage",
        }
    }
}
fn owned(c: &Consumer, i: usize) -> bool {
    matches!(c, Consumer::Meter { .. })
        && [Probe::Current, Probe::Timing]
            .iter()
            .any(|p| c.id() == p.id(i))
}
impl Detail {
    pub(super) fn has_probe(&self, i: usize) -> bool {
        self.consumers
            .borrow()
            .iter()
            .any(|c| c.active() && owned(c, i))
    }
    pub(crate) fn end_probes(&self, i: usize) {
        self.requested.set(false);
        self.consumers.borrow_mut().retain(|c| !owned(c, i));
    }
    pub(super) fn close(&self, consumers: &mut [Consumer], i: usize) -> bool {
        let mut any = false;
        for c in consumers.iter_mut().filter(|c| owned(c, i)) {
            if let Consumer::Meter { closed, .. } = c {
                any |= !*closed;
                *closed = true;
            }
        }
        self.requested.set(false);
        any
    }
    pub(crate) fn attached(&self, i: usize, probe: Probe) -> bool {
        self.consumers
            .borrow()
            .iter()
            .any(|c| c.active() && c.id() == probe.id(i))
    }
    pub(crate) fn attach_probe(&self, lamps: &Lamps, probe: Probe) -> Result<String, String> {
        let i = self
            .entered()
            .ok_or("Enter a lamp before attaching an internal probe")?;
        let active = lamps
            .detailed(i)
            .ok_or("The inspected copy has left the room")?;
        let id = probe.id(i);
        let output = probe.output();
        let mut requests = self.consumers.borrow_mut();
        requests.retain(|c| c.id() != id);
        requests.push(Consumer::Meter {
            id,
            closed: false,
            outputs: vec![output.into()],
        });
        self.focus.set(BEHAVIOR);
        let pinned = self.policies.borrow()[BEHAVIOR] == Policy::Pin;
        let running = lamps.due(i).is_some();
        self.requested
            .set(pinned && running && lamps.solver() && !active);
        let next = if active {
            "reading the detailed circuit"
        } else if !lamps.solver() {
            "unavailable · the detailed circuit is requested but the solver is unavailable"
        } else if !running {
            "unavailable · detailed circuit requested · Start in detail to compute it"
        } else if pinned {
            "unavailable · detailed circuit requested · timed light pinned · Accept for this use to suspend the pin"
        } else {
            "unavailable · detailed circuit requested · Run in detail to compute it"
        };
        Ok(format!("Copy {} · {output} · {next}", i + 1))
    }
    pub(crate) fn started_in_detail(&self, i: usize) {
        if self.entered() == Some(i) {
            self.requested.set(false);
            if self.policies.borrow()[BEHAVIOR] == Policy::Pin {
                *self.temporary.borrow_mut() = Some((BEHAVIOR, Policy::Pin));
            }
        }
    }
    pub(crate) fn timing_reading(&self, lamps: &Lamps) -> String {
        let Some(i) = self.entered().filter(|&i| self.attached(i, Probe::Timing)) else {
            return "No active timing probe".into();
        };
        match lamps.sense(i) {
            Some(v) => format!(
                "Copy {} · SENSE to RET · {v:.6} V · detailed circuit",
                i + 1
            ),
            None => format!(
                "Copy {} · SENSE voltage unavailable · detailed circuit requested",
                i + 1
            ),
        }
    }
    #[cfg(test)]
    pub(crate) fn probe_needs(&self, i: usize) -> std::collections::BTreeSet<String> {
        super::resolve(&self.consumers.borrow(), i)
            .unwrap()
            .required
            .remove(&super::copy_object(i))
            .unwrap_or_default()
    }
}

pub(super) fn controls(w: &mut World, section: NodeIdx, row: NodeIdx, view: &Rc<Castle>) {
    for (label, probe) in [
        ("Attach internal probe", Probe::Timing),
        ("Attach current probe", Probe::Current),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(s) = v.shared(w) else { return };
            let text = s.work.detail.attach_probe(&s.work.lamps.borrow(), probe);
            s.changed(w);
            v.say(w, text.unwrap_or_else(|why| why))
        });
    }
    let v = view.clone();
    super::super::value(w, section, "Timing probe", move |w| {
        let Some(s) = v.shared(w) else {
            return Arc::from("No project");
        };
        let _ = w.get(s.turn);
        let _ = w.get(s.work.progress);
        Arc::from(s.work.detail.timing_reading(&s.work.lamps.borrow()))
    });
}
