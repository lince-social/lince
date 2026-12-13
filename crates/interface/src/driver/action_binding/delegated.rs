//! Route an operator-authorized request from this placement's controls to a chosen
//! local Fiote conversation. The returned scalar is subject to the native action's
//! range, focus and generation checks. No reply or request is saved on the device.
use super::*;
use std::{cell::Cell, sync::OnceLock, time::Duration};
use tokio::runtime::Handle;

#[derive(Clone, Default)]
pub(crate) struct Connection(Arc<OnceLock<(Handle, Arc<cell::fiote::Host>)>>);
impl Connection {
    pub(crate) fn attach(&self, runtime: Handle, host: Arc<cell::fiote::Host>) {
        let _ = self.0.set((runtime, host));
    }
}
type Invoke = Rc<dyn Fn(&mut World, f64)>;
pub(super) fn controls(
    w: &mut World,
    p: NodeIdx,
    pid: Pid,
    serial: &Rc<Cell<u64>>,
    send: Invoke,
    status: Signal<Arc<str>>,
    controls: Rc<controller::Panel>,
) {
    let thread = look::input(
        w,
        p,
        LayoutStyle::default(),
        "Fiote conversation UID",
        "",
        128,
    );
    let instruction = look::input(
        w,
        p,
        LayoutStyle::default(),
        "Requested lamp adjustment",
        "Set to one quarter of full brightness",
        240,
    );
    let reply = w.signal(None::<(u64, Result<f64, String>)>);
    let current = serial.clone();
    let pending = Rc::new(Cell::new(None));
    let active = pending.clone();
    w.effect(move |w| {
        if let Some((id, result)) = w.get(reply)
            && id == current.get()
            && active.get() == Some(id)
        {
            active.set(None);
            match result {
                Ok(level) => w.untrack(|w| send(w, level)),
                Err(reason) => w.set(status, reason.into()),
            }
        }
    });
    let request_serial = serial.clone();
    let latest = pending.clone();
    look::button(w, p, "Delegate lamp action to Fiote", move |w| {
        let thread = look::field_text(w, thread);
        let instruction = look::field_text(w, instruction);
        if !nucleus::valid_uid(&thread, "r") || instruction.trim().is_empty() {
            w.set(
                status,
                Arc::from("Choose a local conversation and a lamp adjustment."),
            );
            return;
        }
        let Some((runtime, host)) = w.ext::<Connection>().and_then(|c| c.0.get().cloned()) else {
            w.set(status, Arc::from("Fiote is unavailable in this session."));
            return;
        };
        controls.manual(w);
        let generation = request_serial.get().wrapping_add(1);
        request_serial.set(generation);
        latest.set(Some(generation));
        let poster = w.poster();
        let request = format!("lamp-{}-{}", pid.ulid(), Pid::generate().ulid());
        let prompt = format!(
            "Choose a normalized lamp brightness for this adjustment: {instruction}. Return exactly one decimal number between 0 and 1. This answer controls only the brightness of this lamp."
        );
        w.set(status, "Waiting for the delegated lamp level.".into());
        runtime.spawn(async move {
            let result = async {
                let turn = host
                    .start_physical_request(&request, &thread, &prompt)
                    .await?;
                let answer = tokio::time::timeout(Duration::from_secs(120), async {
                    loop {
                        if let Some(answer) = host.physical_reply(&turn).await? {
                            return Ok::<String, String>(answer);
                        }
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                })
                .await;
                let answer = match answer {
                    Ok(result) => result?,
                    Err(_) => {
                        host.stop_physical_request(&turn).await?;
                        return Err("Delegation expired.".into());
                    }
                };
                let value = answer
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| "Fiote returned no numeric lamp level.")?;
                if !(0.0..=1.0).contains(&value) {
                    return Err("Fiote level exceeds the lamp's normalized range.".into());
                }
                Ok(value)
            }
            .await;
            poster.post(move |w| {
                if w.peek(reply).is_some() {
                    w.set(reply, Some((generation, result)));
                }
            });
        });
    });
    let serial = serial.clone();
    look::button(w, p, "Cancel delegated lamp action", move |w| {
        // Cancel this delegate only. A controller may already be using a
        // newer generation and still needs its independent expiry timer.
        if pending.take() == Some(serial.get()) {
            w.set(status, "Delegated action canceled.".into());
        }
    });
}
