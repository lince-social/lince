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

fn level(answer: &str) -> Result<f64, String> {
    let value = answer
        .trim()
        .parse::<f64>()
        .map_err(|_| "Fiote returned no numeric lamp level.")?;
    if !(0.0..=1.0).contains(&value) {
        return Err("Fiote level exceeds the lamp's normalized range.".into());
    }
    Ok(value)
}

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
    let newest = Rc::new(Cell::new(None));
    let active = newest.clone();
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
    let pending = Rc::new(RefCell::new(None::<tokio::sync::oneshot::Sender<()>>));
    let close = pending.clone();
    w.on_cleanup(move |_| {
        close.borrow_mut().take();
    });
    let cancel = pending.clone();
    let latest = newest.clone();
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
        let (stop, mut stopped) = tokio::sync::oneshot::channel();
        *pending.borrow_mut() = Some(stop);
        let poster = w.poster();
        let request = format!("lamp-{}-{}", pid.ulid(), Pid::generate().ulid());
        let prompt = format!(
            "Choose a normalized lamp brightness for this adjustment: {instruction}. Return exactly one decimal number between 0 and 1. This answer controls only the brightness of this lamp."
        );
        w.set(status, "Waiting for the delegated lamp level.".into());
        runtime.spawn(async move {
            let result = async {
                if !matches!(
                    stopped.try_recv(),
                    Err(tokio::sync::oneshot::error::TryRecvError::Empty)
                ) {
                    return Err("Delegation cancelled.".into());
                }
                let turn = host
                    .start_physical_request(&request, &thread, &prompt)
                    .await?;
                let answer = tokio::time::timeout(Duration::from_secs(120), async {
                    loop {
                        tokio::select! {
                            biased;
                            _ = &mut stopped => {
                                host.stop_physical_request(&turn).await?;
                                return Err("Delegation cancelled.".to_string());
                            }
                            answer = host.physical_reply(&turn) => {
                                if let Some(answer) = answer? {
                                    return Ok::<String, String>(answer);
                                }
                            }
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
                level(&answer)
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
        cancel.borrow_mut().take();
        // Leave a newer controller and its own expiry deadline intact.
        if newest.take() == Some(serial.get()) {
            w.set(status, "Delegated action canceled.".into());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_bounded_scalar_answer_reaches_the_native_lamp_mapping() {
        let mut binding = Binding::new(&Config::default()).unwrap();
        assert_eq!(binding.invoke(level(" 0.25\n").unwrap()).unwrap(), 200.);
        for answer in ["0.25 lm", "NaN", "inf", "-0.01", "1.01", "0.25\n1"] {
            assert!(level(answer).is_err());
        }
        let mut remapped = Binding::new(&Config {
            key: u32::from('k'),
            maximum_lumens: 400.,
        })
        .unwrap();
        assert_eq!(remapped.invoke(level("0.25").unwrap()).unwrap(), 100.);
    }
}
