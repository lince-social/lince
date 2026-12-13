//! Local scalar action owner for a running Activity. Model work and disk I/O
//! are jobs. A result can reach the native input only at the same observed
//! values and manual generation, with a finite hold and an independent timer
//! to restore the last ordinary command.
pub(crate) mod policy;
use super::*;
use crate::driver::bench_castle::Folder;
use lince_content::{jobs::JobId, world::TimerId};
use lince_laboratory::geist::{
    Digest,
    control::{
        Decision, Mode, Schema,
        store::{self, Snapshot},
    },
    short,
};
use policy::Policy;
#[cfg(test)]
mod tests;
use std::{
    cell::Cell,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

pub(crate) fn scroll(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        lince_content::rows::NodeKind::Scroll,
        look::column_layout().h(Sizing::Fill(1.)).gap(6.).scroll_y(),
        lince_content::style::Visual::NONE,
    )
}

const OFFER: &str = "Send lamp to Geist";
const EXAMPLE: &str = "Record lamp example";
const REVIEW: &str = "Review lamp controller";
const RUN: &str = "Run lamp controller";
const RELEASE: &str = "Release lamp controller";

pub(crate) type Capture = Rc<dyn Fn(&World) -> Result<Snapshot, String>>;
pub(crate) type Invoke = Rc<dyn Fn(&mut World, f64) -> Result<(), String>>;

pub(crate) fn observation(
    identity: String,
    revision: u64,
    action: Channel,
    current: f64,
    readings: impl IntoIterator<Item = (Channel, f64)>,
) -> Result<Snapshot, String> {
    let mut inputs = vec![action.clone()];
    let mut values = vec![Some(current)];
    for (channel, x) in readings {
        inputs.push(channel);
        values.push(Some(x));
    }
    let snapshot = Snapshot {
        schema: Schema {
            identity,
            revision,
            inputs,
            outputs: vec![action],
        },
        values,
    };
    snapshot.validate()?;
    Ok(snapshot)
}

struct Approval {
    policy: Digest,
    source: Snapshot,
    result: Option<f64>,
}

struct Session {
    controller: Policy,
    policy: Digest,
    period: u64,
    hold: u64,
    time: u64,
    left: u32,
    expected: Option<Option<f64>>,
}

enum ResultView {
    Message(String),
    Review(Approval),
    Run(Session),
}

fn model_request(
    action: &str,
    dir: PathBuf,
    mut source: Snapshot,
    expected: Option<(Digest, Option<f64>)>,
    entry: &[String; 4],
    stop: impl Fn() -> bool,
) -> Result<ResultView, String> {
    if action == OFFER {
        store::offer(&dir, &source)?;
        return Ok(ResultView::Message(
            "Lamp selection sent. Choose Use selection in Geist.".into(),
        ));
    }
    if action == EXAMPLE {
        let episode = entry[0]
            .trim()
            .parse::<u64>()
            .map_err(|_| "Enter an episode number")?;
        let value = entry[1]
            .trim()
            .parse::<f64>()
            .map_err(|_| "Enter the desired output")?;
        let inputs = source
            .values
            .iter()
            .copied()
            .collect::<Option<Vec<_>>>()
            .ok_or("Missing lamp input")?;
        store::capture(&dir, &source.schema, &inputs, Some(&[value]), episode)?;
        return Ok(ResultView::Message(format!(
            "Recorded lamp episode {episode} · desired input {value}"
        )));
    }
    let deployment = store::attached(&dir, &source.schema)?;
    let path = entry[3].trim();
    let policy = deployment.identity(path)?;
    let mut controller = deployment.controller(&source, Mode::Shadow, path)?;
    if action == REVIEW {
        controller.tick(&mut source, 0, stop)?;
        let result = controller.commands().first().map(|c| c.value);
        return Ok(ResultView::Review(Approval {
            policy,
            source,
            result,
        }));
    }
    let (reviewed, value) = expected.ok_or("Review the attached controller")?;
    if reviewed != policy {
        return Err("The controller or service changed. Review it again.".into());
    }
    let left = entry[2]
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|n| (1..=10000).contains(n))
        .ok_or("Run 1 to 10000 periods")?;
    Ok(ResultView::Run(Session {
        controller,
        policy,
        period: deployment.binding().period_ns,
        hold: deployment.binding().hold_ns,
        left,
        time: 0,
        expected: path.is_empty().then_some(value),
    }))
}

pub(crate) struct Panel {
    dir: Option<PathBuf>,
    serial: Rc<Cell<u64>>,
    read: Capture,
    write: Invoke,
    status: Signal<Arc<str>>,
    job: Cell<Option<JobId>>,
    cancel: RefCell<Arc<AtomicBool>>,
    timer: Cell<Option<TimerId>>,
    hold: Cell<Option<TimerId>>,
    ordinary: Cell<Option<(u64, f64)>>,
    approval: RefCell<Option<Approval>>,
}

impl Panel {
    pub(crate) fn new(
        w: &mut World,
        serial: Rc<Cell<u64>>,
        read: Capture,
        write: Invoke,
    ) -> Rc<Self> {
        let dir = w.ext::<Folder>().map(|v| v.0.join("geist"));
        let panel = Rc::new(Self {
            dir,
            serial,
            read,
            write,
            status: w.signal(Arc::<str>::from(
                "Offer this placement to Geist, then review a saved controller.",
            )),
            job: Cell::new(None),
            cancel: RefCell::new(Arc::default()),
            timer: Cell::new(None),
            hold: Cell::new(None),
            ordinary: Cell::new(None),
            approval: RefCell::new(None),
        });
        let close = panel.clone();
        w.on_cleanup(move |w| {
            let _ = close.stop(w);
        });
        panel
    }

    pub(crate) fn build(self: &Rc<Self>, w: &mut World, p: NodeIdx) {
        let row = look::column(w, p, 2.);
        look::paragraph(w, p, look::SMALL, look::MUTED, policy::NOTICE);
        let inputs = [
            look::field(w, row, "Lamp episode", "1", 20),
            look::field(w, row, "Desired lamp input", "1", 32),
            look::field(w, row, "Lamp periods", "20", 5),
            look::field(w, row, "Lamp model socket (optional)", "", 256),
        ];
        let row = look::wrap_row(w, p);
        for action in [OFFER, EXAMPLE, REVIEW, RUN, RELEASE] {
            let panel = self.clone();
            look::button(w, row, action, move |w| {
                if action == RELEASE {
                    let msg = panel
                        .stop(w)
                        .map_or_else(|e| e, |_| "Lamp controller released".into());
                    w.set(panel.status, msg.into());
                    return;
                }
                let values = inputs.map(|node| look::field_text(w, node));
                if let Err(e) = panel.request(w, action, values) {
                    w.set(panel.status, e.into());
                }
            });
        }
        let status = self.status;
        look::status(w, p, "Lamp controller status", move |w| w.get(status));
    }

    /// The native keyboard, mapping, proximity and Fiote actions take
    /// precedence immediately. They never have to await a pending model.
    pub(crate) fn manual(&self, w: &mut World) {
        if self.job.get().is_some()
            || self.timer.get().is_some()
            || self.hold.get().is_some()
            || self.approval.borrow().is_some()
        {
            let msg = self
                .stop(w)
                .map_or_else(|e| e, |_| "Manual lamp control".into());
            w.set(self.status, msg.into());
        }
    }

    fn restore(&self, w: &mut World) -> Result<(), String> {
        if let Some(id) = self.hold.take() {
            w.cancel_timer(id);
        }
        if let Some((serial, prior)) = self.ordinary.take()
            && serial == self.serial.get()
        {
            (self.write)(w, prior)?;
        }
        Ok(())
    }

    fn stop(&self, w: &mut World) -> Result<(), String> {
        self.cancel.borrow().store(true, Ordering::Release);
        self.approval.borrow_mut().take();
        if let Some(job) = self.job.take() {
            w.cancel_job(job);
        }
        if let Some(timer) = self.timer.take() {
            w.cancel_timer(timer);
        }
        let result = self.restore(w);
        // A due timer may already have left the queue. Its generation must
        // also fail even when cancellation cannot find its timer id.
        self.serial.set(self.serial.get().wrapping_add(1));
        result
    }

    fn refuse(&self, w: &mut World, reason: String) {
        let outcome = self.stop(w);
        if w.rt.signal_alive(self.status.id) {
            w.set(self.status, outcome.err().unwrap_or(reason).into());
        }
    }

    fn request(
        self: &Rc<Self>,
        w: &mut World,
        action: &'static str,
        entry: [String; 4],
    ) -> Result<(), String> {
        let dir = self.dir.clone().ok_or("No local Laboratory folder")?;
        if self.job.get().is_some() || self.timer.get().is_some() || self.hold.get().is_some() {
            return Err("Lamp controller busy. Release it before another request.".into());
        }
        let source = (self.read)(w)?;
        if source.values.first().copied().flatten().is_none() || source.schema.outputs.len() != 1 {
            return Err("This lamp requires a current input and one writable channel.".into());
        }
        if action == REVIEW {
            self.approval.borrow_mut().take();
        }
        let expected = if action == RUN {
            let review = self
                .approval
                .borrow_mut()
                .take()
                .ok_or("Review this lamp controller before running it")?;
            if review.source != source {
                return Err("The lamp changed. Review the controller again.".into());
            }
            // Displace a pending delegate only on explicit activation.
            self.serial.set(self.serial.get().wrapping_add(1));
            Some((review.policy, review.result))
        } else {
            None
        };
        let token = self.serial.get();
        let panel = self.clone();
        let current = source.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        *self.cancel.borrow_mut() = cancel.clone();
        let job = w.job(
            move || {
                model_request(action, dir, source, expected, &entry, || {
                    cancel.load(Ordering::Acquire)
                })
            },
            move |w, answer| {
                if !panel.valid(w, token) {
                    return;
                }
                panel.job.set(None);
                if (panel.read)(w).as_ref().ok() != Some(&current) {
                    panel.refuse(w, "Lamp state changed while waiting".into());
                    return;
                }
                match answer {
                    Err(e) => panel.refuse(w, e),
                    Ok(ResultView::Message(msg)) => w.set(panel.status, msg.into()),
                    Ok(ResultView::Review(approval)) => {
                        let value = approval.result.map_or_else(
                            || "no new input".into(),
                            |v| format!("{} = {v}", approval.source.schema.outputs[0].name),
                        );
                        w.set(
                            panel.status,
                            format!("Reviewed {} · {value}", short(approval.policy)).into(),
                        );
                        *panel.approval.borrow_mut() = Some(approval);
                    }
                    Ok(ResultView::Run(session)) => panel.step(w, token, session),
                }
            },
        );
        self.job.set(Some(job));
        w.set(self.status, "Reading lamp controller…".into());
        Ok(())
    }

    fn valid(&self, w: &World, token: u64) -> bool {
        w.rt.signal_alive(self.status.id) && token == self.serial.get()
    }

    fn step(self: &Rc<Self>, w: &mut World, token: u64, mut session: Session) {
        if !self.valid(w, token) {
            return;
        }
        let mut snapshot = match (self.read)(w) {
            Ok(s) => s,
            Err(e) => {
                self.refuse(w, e);
                return;
            }
        };
        let current = snapshot.clone();
        let panel = self.clone();
        let cancel = self.cancel.borrow().clone();
        let issued = lince_wire::now_ns();
        let job = w.job(
            move || {
                let result = session.controller.tick(&mut snapshot, session.time, || {
                    cancel.load(Ordering::Acquire)
                });
                (session, result)
            },
            move |w, (mut session, answer)| {
                if !panel.valid(w, token) {
                    return;
                }
                panel.job.set(None);
                let elapsed = lince_wire::now_ns().saturating_sub(issued);
                if elapsed >= session.period || (panel.read)(w).as_ref().ok() != Some(&current) {
                    panel.refuse(
                        w,
                        "The lamp input changed or the decision missed its period. Review timing."
                            .into(),
                    );
                    return;
                }
                let decision = match answer {
                    Ok(v) => v,
                    Err(e) => {
                        panel.refuse(w, e);
                        return;
                    }
                };
                let input = session.controller.commands().first().map(|c| c.value);
                if session.time == 0 && session.expected.is_some_and(|v| input != v) {
                    panel.refuse(w, "The first decision differs from review".into());
                    return;
                }
                if let Some(value) = input {
                    let Some(prior) = current.values.first().copied().flatten() else {
                        panel.refuse(w, "The ordinary lamp input is no longer available".into());
                        return;
                    };
                    if elapsed >= session.hold {
                        panel.refuse(w, "The lamp command expired before delivery".into());
                        return;
                    }
                    if let Err(e) = (panel.write)(w, value) {
                        panel.refuse(w, e);
                        return;
                    }
                    if panel.ordinary.get().is_none() {
                        panel.ordinary.set(Some((token, prior)));
                    }
                    if let Some(id) = panel.hold.take() {
                        w.cancel_timer(id);
                    }
                    let expire = panel.clone();
                    panel
                        .hold
                        .set(Some(w.after(session.hold - elapsed, move |w| {
                            if !expire.valid(w, token) {
                                return;
                            }
                            expire.hold.set(None);
                            if let Err(e) = expire.restore(w) {
                                expire.refuse(w, e);
                            } else if expire.valid(w, token)
                                && expire.timer.get().is_none()
                                && expire.job.get().is_none()
                            {
                                w.set(
                                    expire.status,
                                    "Completed · ordinary lamp input restored".into(),
                                );
                            }
                        })));
                } else if decision == Decision::Expired
                    && let Err(e) = panel.restore(w)
                {
                    panel.refuse(w, e);
                    return;
                }
                session.left -= 1;
                w.set(
                    panel.status,
                    format!(
                        "Controller {} · {} · {} periods left",
                        short(session.policy),
                        input.map_or_else(|| format!("{decision:?}"), |v| format!("input {v}")),
                        session.left
                    )
                    .into(),
                );
                if session.left > 0 {
                    let Some(next) = session.time.checked_add(session.period) else {
                        panel.refuse(w, "Lamp clock overflow".into());
                        return;
                    };
                    session.time = next;
                    let future = panel.clone();
                    panel
                        .timer
                        .set(Some(w.after(session.period - elapsed, move |w| {
                            if !future.valid(w, token) {
                                return;
                            }
                            future.timer.set(None);
                            future.step(w, token, session);
                        })));
                }
            },
        );
        self.job.set(Some(job));
    }
}
