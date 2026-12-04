//! A login attaches to the agent's existing private PTY. Keys travel directly to
//! the Cell that opened it. The Scene journal and conversation never see them.
use crate::{
    adapter::runs::{Outcome, RunCtx},
    bus::{Progress, Reply},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use lince_components::terminal::{BG, FG, Vt, key_bytes};
use lince_content::{
    reactive::RtExt,
    rows::{NodeIdx, Role, Semantics},
    runs::RunState,
    style::{LayoutStyle, Sizing, TextStyle, Visual},
    term::{Cell, Grid, TermShared},
    vocab::Mods,
    world::World,
};
use lince_controls::look;
use std::{rc::Rc, sync::Arc, time::Duration};
use tokio::sync::{mpsc, watch};
use transport::fiote::Service;

pub(crate) const PREFIX: &str = "fiote.login-terminal ";

struct Attached {
    shared: Arc<TermShared>,
    input: mpsc::Sender<Vec<u8>>,
    size: watch::Sender<(u16, u16)>,
}
struct Close {
    cell: cell::CellRuntime,
    record: String,
    login: String,
}
impl Drop for Close {
    fn drop(&mut self) {
        let Some(host) = self.cell.fiote.clone() else {
            return;
        };
        let request = cell::FioteTerminalRequest {
            record: self.record.clone(),
            login: self.login.clone(),
            offset: 0,
            input: Default::default(),
            cols: 80,
            rows: 24,
            close: true,
        };
        tokio::spawn(async move {
            let _ = host.terminal(request).await;
        });
    }
}

pub(crate) async fn serve(
    cell: cell::CellRuntime,
    identity: (String, String),
    ctx: RunCtx,
) -> Outcome {
    let (record, login) = identity;
    if !nucleus::valid_uid(&record, "r") || login.is_empty() || login.len() > 256 {
        return Err("Invalid terminal login".into());
    }
    let host = cell
        .fiote
        .clone()
        .ok_or("Fiote is unavailable in this Cell")?;
    let _close = Close {
        cell,
        record: record.clone(),
        login: login.clone(),
    };
    let blank = Cell::blank(FG, BG);
    let mut grid = Grid::new(80, 24, blank);
    let shared = TermShared::new(Grid::new(80, 24, blank));
    let mut vt = Vt::new();
    let (input, mut rx) = mpsc::channel::<Vec<u8>>(128);
    let (size, mut sizes) = watch::channel((80u16, 24u16));
    let attachment = Arc::new(Attached {
        shared: shared.clone(),
        input,
        size,
    });
    let reply = Reply::new(attachment);
    ctx.progress(Progress {
        partial: Some(reply.clone()),
        ..Default::default()
    });
    let mut offset = 0;
    let mut input = Vec::new();
    loop {
        let (cols, rows) = *sizes.borrow_and_update();
        if (grid.cols(), grid.rows()) != (cols, rows) {
            let shift = grid.resize(cols, rows);
            vt.fit(&grid, shift);
        }
        let frame = host
            .terminal(cell::FioteTerminalRequest {
                record: record.clone(),
                login: login.clone(),
                offset,
                input: cell::FioteSecret(STANDARD.encode(&input)),
                cols,
                rows,
                close: false,
            })
            .await?;
        input.fill(0);
        input.clear();
        if frame.trimmed {
            vt = Vt::new();
            grid = Grid::new(cols, rows, blank);
            ctx.progress(Progress {
                partial: Some(reply.clone()),
                note: Some("Older login output was discarded".into()),
                ..Default::default()
            });
        }
        let bytes = STANDARD
            .decode(&frame.data_base64)
            .map_err(|_| "Invalid terminal frame")?;
        vt.feed(&mut grid, &bytes);
        shared.publish(&mut grid);
        if let Some(reason) = frame.error {
            return Err(reason.into());
        }
        let page_full = bytes.len() == 32768 && frame.next > offset;
        offset = frame.next;
        if page_full {
            continue;
        }
        if let Some(code) = frame.exit {
            return Ok(Some(Reply::new(format!(
                "Login command ended ({code}). Check connection to confirm access."
            ))));
        }
        tokio::select! {
            next=rx.recv()=>{input=next.ok_or("Private terminal closed")?;}
            changed=sizes.changed()=>{changed.map_err(|_|"Private terminal closed")?;}
            _=tokio::time::sleep(Duration::from_millis(150))=>{}
        }
    }
}

pub(super) fn install(w: &mut World) {
    w.set_ext(Rc::new(lince_component_hosts::FioteLoginTerminal(Rc::new(
        mount,
    ))));
}
fn mount(w: &mut World, parent: NodeIdx, record: &str, login: &str) {
    let Ok(body) = serde_json::to_string(&(record, login)) else {
        return;
    };
    let item = w.rows.item[parent as usize];
    let id = w.run(Some(item), None, &format!("{PREFIX}{body}"));
    w.on_cleanup(move |w| w.forget_run(id));
    let attached = w.signal(false);
    let channel = Rc::new(std::cell::RefCell::new(None::<Arc<Attached>>));
    let saved = channel.clone();
    let status = w.signal(Arc::<str>::from("Opening private login terminal"));
    w.effect(move |w| match w.run_state(id) {
        Some(RunState::Running(p)) => {
            if let Some(port) = p.partial.as_ref().and_then(|r| r.get::<Arc<Attached>>()) {
                if saved.borrow().is_none() {
                    saved.replace(Some(port.clone()));
                    w.set(attached, true);
                }
                w.set(
                    status,
                    p.note
                        .unwrap_or_else(|| "Private login · click the terminal to type".into()),
                );
            }
        }
        Some(RunState::Done(Some(r))) => {
            if let Some(s) = r.get::<String>() {
                w.set(status, s.as_str().into());
            }
        }
        Some(RunState::Failed(e)) => w.set(status, e),
        _ => (),
    });
    w.effect(move |w| {
        if !w.get(attached) {
            return;
        }
        let Some(port) = channel.borrow().clone() else {
            return;
        };
        let n = w.terminal(
            parent,
            LayoutStyle::default()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fixed(394.)),
            Visual {
                fill: BG,
                ..Visual::NONE
            },
            port.shared.clone(),
            TextStyle {
                face: 1,
                size: 14.,
                line_height: 1.25,
                colour: FG,
            },
        );
        w.semantics(
            n,
            Semantics {
                role: Role::TextInput,
                name: Some("Private Fiote login terminal".into()),
                ..Default::default()
            },
        );
        let size = port.size.clone();
        w.terminal_on_size(
            n,
            Rc::new(move |cols, rows| {
                size.send_replace((cols.clamp(10, 240), rows.clamp(4, 100)));
            }),
        );
        let send = move |w: &mut World, bytes: Vec<u8>| {
            if bytes.len() > 4096 {
                w.set(status, "Paste at most 4 KiB at a time".into());
                return;
            }
            if port.input.try_send(bytes).is_err() {
                w.set(
                    status,
                    "Login input is busy or the terminal has ended".into(),
                );
            }
            w.term_follow(n);
        };
        let send = Rc::new(send);
        let handlers = w.rows.handlers.entry(n).or_default();
        handlers.focusable = true;
        let key = send.clone();
        handlers.key_mods = Some(Rc::new(move |w, _, ks, mods, _| {
            if mods.has(Mods::CTRL) && ks == 0xff09 {
                w.set_focus(None);
                return true;
            }
            if mods.has(Mods::CTRL | Mods::SHIFT) && matches!(ks, 86 | 118) {
                w.paste(item);
                return true;
            }
            if let Some(bytes) = key_bytes(ks, mods) {
                key(w, bytes);
                true
            } else {
                false
            }
        }));
        handlers.text = Some(Rc::new(move |w, _, text| {
            send(
                w,
                text.replace("\r\n", "\r").replace('\n', "\r").into_bytes(),
            );
            true
        }));
        w.hit_dirty.insert(item);
    });
    look::status(w, parent, "Private login", move |w| w.get(status));
}
