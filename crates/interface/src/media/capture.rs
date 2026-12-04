//! Privacy settings use the same Stage placement identity for inspect, comparison and save.
//! A window also names its Wayland surface so a recycled Stage slot cannot acquire its grant.
use crate::{programs::Programs, store::Placing};
use lince_content::{
    jobs::Poster,
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::{ShellEvent, World},
};
use lince_controls::look;
use lince_scene::Pid;
use lince_stage::{host::Host, stage::Stage};
use lince_wire::Placed;
use std::{rc::Rc, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub placed: Placed,
    pid: Option<Pid>,
    surface: Option<u64>,
    workspace: u8,
    allowed: bool,
    title: Arc<str>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: u64,
    pub client: u64,
    pub label: Arc<str>,
}
#[derive(Clone, Debug)]
pub enum Change {
    Inspect,
    Set(Target, bool),
    Stop(Session),
}
pub struct Job {
    op: Change,
    poster: Poster,
    state: Signal<View>,
    status: Signal<Arc<str>>,
}
#[derive(Clone, Default, PartialEq, Eq)]
struct View {
    targets: Vec<Target>,
    sessions: Vec<Session>,
}
struct Live(Signal<Vec<Session>>);

pub fn install(w: &mut World) {
    let sessions = w.signal(Vec::new());
    w.set_ext(Rc::new(Live(sessions)));
    w.set_ext(Rc::new(lince_component_hosts::CapturePage(Rc::new(page))));
}

pub fn publish(w: &mut World, sessions: Vec<Session>) {
    if let Some(live) = w.ext::<Live>() {
        let previous = w.peek(live.0).unwrap_or_default();
        if sessions != previous {
            if !sessions.is_empty() {
                w.notices.push(
                    format!("External capture active · {} session(s)", sessions.len()).into(),
                );
            }
            w.set(live.0, sessions);
        }
    }
}

fn page(w: &mut World, parent: NodeIdx) {
    let Some(adder) = w.ext::<Placing>().and_then(|p| p.adder.clone()) else {
        return;
    };
    let Some(live) = w.ext::<Live>() else { return };
    look::heading(w, parent, "External capture and sharing");
    let state = w.signal(View::default());
    let status = w.signal(Arc::<str>::from(""));
    let ask = Rc::new(move |w: &mut World, op| {
        if !adder.capture(Job {
            op,
            poster: w.poster(),
            state,
            status,
        }) {
            w.set(status, "The display host is unavailable".into());
        }
    });
    ask(w, Change::Inspect);
    let refresh = ask.clone();
    look::button(w, parent, "Refresh selected items and windows", move |w| {
        refresh(w, Change::Inspect)
    });
    let refresh = ask.clone();
    w.on_shell(Rc::new(move |w, e| {
        if matches!(
            e,
            ShellEvent::Selection { .. } | ShellEvent::WorkspaceShown { .. }
        ) {
            refresh(w, Change::Inspect);
        }
    }));
    look::status(w, parent, "Capture status", move |w| w.get(status));
    let choices = look::column(w, parent, 4.);
    let edit = ask.clone();
    look::keyed(
        w,
        choices,
        move |w| w.get(state).targets,
        move |w, root, target: &Target| {
            let col = look::column(w, root, 2.);
            let draft = w.signal(target.allowed);
            let t = target.clone();
            look::label(w, col, look::BODY, look::INK, &t.title);
            look::toggle(
                w,
                col,
                move |w| {
                    if w.get(draft) {
                        "Allowed in capture"
                    } else {
                        "Excluded from capture"
                    }
                    .into()
                },
                move |w| {
                    let value = w.get(draft);
                    w.set(draft, !value);
                },
            );
            let row = look::row(w, col, 3.);
            let apply = edit.clone();
            look::button(w, row, "Save capture setting", move |w| {
                let value = w.get(draft);
                apply(w, Change::Set(t.clone(), value));
            });
            let refresh = edit.clone();
            let original = target.allowed;
            look::button(w, row, "Cancel / refresh", move |w| {
                w.set(draft, original);
                refresh(w, Change::Inspect);
            });
            col
        },
    );
    let list = look::column(w, parent, 3.);
    let live = live.0;
    look::status(w, list, "Sharing sessions", move |w| {
        let list = w.get(live);
        if list.is_empty() {
            "No active external capture sessions".into()
        } else {
            format!("Sharing · {} session(s)", list.len()).into()
        }
    });
    look::keyed(
        w,
        list,
        move |w| w.get(live),
        move |w, parent, session: &Session| {
            let op = ask.clone();
            let session = session.clone();
            look::button(
                w,
                parent,
                &format!("Stop {} · connection {}", session.label, session.client),
                move |w| op(w, Change::Stop(session.clone())),
            )
        },
    );
}

fn selected<H: Host>(stage: &Stage<H>, programs: &Programs) -> Vec<Target> {
    let natives = stage.selection().into_iter().map(Placed::Item);
    let windows = stage.selected_windows().into_iter().map(Placed::Window);
    natives
        .chain(windows)
        .filter_map(|placed| {
            let (row, surface) = match placed {
                Placed::Item(item) => (stage.item_row(item)?, None),
                Placed::Window(window) => (
                    stage.window_row(window)?,
                    Some(programs.capture_surface(window)?),
                ),
            };
            let (pid, allowed) = stage.capture_policy(row);
            if surface.is_none() && pid.is_none() {
                return None;
            }
            let placements = &stage.shell().placements;
            Some(Target {
                placed,
                pid,
                surface,
                workspace: placements.workspace[row as usize],
                allowed,
                title: placements.summary_title[row as usize]
                    .clone()
                    .unwrap_or_else(|| format!("{placed:?}").into()),
            })
        })
        .collect()
}

pub fn apply<H: Host>(stage: &mut Stage<H>, programs: Option<&mut Programs>, job: Job) {
    let state = job.state;
    let status = job.status;
    let Some(programs) = programs.filter(|p| !p.locked()) else {
        job.poster.post(move |w| if w.rt.signal_alive(state.id) {
            w.set(state, View::default()); w.set(status, "Capture controls require an unlocked compositor. Your host controls its own capture sessions.".into());
        });
        return;
    };
    let targets = selected(stage, programs);
    let result: Result<&str, &str> = match job.op {
        Change::Inspect => {
            Ok("Choose a placement to change whether it may appear in external capture.")
        }
        Change::Stop(s) => programs
            .stop_capture(&s)
            .then_some("Capture stopped")
            .ok_or("The capture session already ended"),
        Change::Set(t, allowed) if targets.contains(&t) => {
            let row = match t.placed {
                Placed::Item(i) => stage.item_row(i),
                Placed::Window(i) => stage.window_row(i),
            };
            if let Some(row) = row {
                stage.save_capture_policy(row, allowed);
                if let Some(surface) = t.surface {
                    programs.allow_capture(surface, allowed);
                }
                Ok(if t.pid.is_some() {
                    "Capture setting applied to the saved placement"
                } else {
                    "Capture setting applied to this window"
                })
            } else {
                Err("The original placement is unavailable")
            }
        }
        Change::Set(_, _) => {
            Err("The selection or capture setting changed. Refresh before applying.")
        }
    };
    let view = View {
        targets: selected(stage, programs),
        sessions: programs.sharing(),
    };
    job.poster.post(move |w| {
        publish(w, view.sessions.clone());
        if w.rt.signal_alive(state.id) {
            w.set(state, view);
            w.set(status, result.unwrap_or_else(|e| e).into());
        }
    });
}
