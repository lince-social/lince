//! Privacy settings use the same Stage placement identity for inspect, comparison and save.
//! A window also names its Wayland surface so a recycled Stage slot cannot acquire its grant.
//!
//! Below a program window's capture setting are its two guest grants (stage 026; R0284), apart
//! from it and from each other: "Share with call guests" publishes this window alone as the
//! call's screen source, and, while it is shared, "Let … operate this window" lets one call
//! participant send it pointer and keys. Neither is saved: a lock, the call's end or the window
//! going ends them, and nothing grants them again by itself.
use crate::media::guests;
use crate::{programs::Programs, store::Placing};
use lince_content::{
    jobs::Poster,
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::{ShellEvent, World},
};
use lince_controls::look;
use lince_scene::Pid;
use lince_stage::stage::guests::{GuestError, GuestFeed, GuestShare};
use lince_stage::time::{NS_PER_SEC, Ns};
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
    /// A program window's guest grants (`None` for an element).
    guests: Option<Guests>,
}

/// A window's guest grants as the Stage holds them, with the call's participants.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Guests {
    shared: bool,
    /// What the grant admits and who operates the window, in words.
    line: Arc<str>,
    /// Each participant of the call (key, name) and whether it may operate the window.
    people: Vec<(Arc<str>, Arc<str>, bool)>,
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
    /// Grant (`true`) or revoke a window's guest media.
    Share(Target, bool),
    /// Grant (`true`) or revoke a participant's input on a shared window.
    Operate(Target, Arc<str>, bool),
}
pub struct Job {
    op: Change,
    poster: Poster,
    page: Option<(Signal<View>,Signal<Arc<str>>)>,
}
#[derive(Clone, Default, PartialEq, Eq)]
struct View {
    targets: Vec<Target>,
    sessions: Vec<Session>,
}
struct Live(Signal<Vec<Session>>);
/// Only stopping an existing capture is callable by a behavior. Display and
/// input grants remain with the operator in the sharing editor.
pub(crate) struct Stop(pub Rc<dyn Fn(&mut World,Job)->Result<(),String>>);

impl Stop {
    pub(crate) fn send(&self,w:&mut World,session:Session)->Result<(),String> {
        if !sessions(w).contains(&session) {
            return Err("The capture session ended".into());
        }
        let job=Job{op:Change::Stop(session),poster:w.poster(),page:None};
        (self.0)(w,job)
    }
}

#[cfg(test)]
impl Job {
    pub(crate) fn stopped(self)->Option<Session> {
        if let (Change::Stop(s),None)=(self.op,self.page) {Some(s)} else {None}
    }
}

pub(crate) fn sessions(w:&World)->Vec<Session> {
    w.ext::<Live>().and_then(|live|w.peek(live.0)).unwrap_or_default()
}

pub fn install(w: &mut World) {
    let sessions = w.signal(Vec::new());
    w.set_ext(Rc::new(Live(sessions)));
    w.set_ext(Rc::new(Stop(Rc::new(move |w,job| {
        let adder=w.ext::<Placing>().and_then(|p|p.adder.clone()).ok_or("No capture host")?;
        if !adder.capture(job) {
            return Err("The capture host is unavailable".into());
        }
        Ok(())
    }))));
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
            page:Some((state,status)),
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
            if let Some(g) = &target.guests {
                look::label(w, col, look::SMALL, look::INK, &g.line);
                let row = look::wrap_row(w, col);
                let share = edit.clone();
                let (t, on) = (target.clone(), !g.shared);
                let label = if g.shared {
                    "Stop sharing with call guests"
                } else {
                    "Share with call guests"
                };
                look::button(w, row, label, move |w| {
                    share(w, Change::Share(t.clone(), on))
                });
                if g.shared {
                    for (key, name, granted) in &g.people {
                        let operate = edit.clone();
                        let (t, key, on) = (target.clone(), key.clone(), !granted);
                        let label = if *granted {
                            format!("Stop {name} operating this window")
                        } else {
                            format!("Let {name} operate this window")
                        };
                        look::button(w, row, &label, move |w| {
                            operate(w, Change::Operate(t.clone(), key.clone(), on))
                        });
                    }
                }
            }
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

/// Unix seconds now.
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A window's guest grants in words: whether it is shared, at what rate, for how long, operated
/// by whom.
fn guest_line(share: Option<&GuestShare>, people: &[guests::Person], now: Ns) -> String {
    let Some(s) = share else {
        return if guests::people().is_some() {
            "Not shared with call guests".into()
        } else {
            "Not shared with call guests · join a call to share this window".into()
        };
    };
    let minutes = s.until.saturating_sub(now) / (60 * NS_PER_SEC);
    let mut line = format!(
        "Shared with call guests · {} pictures a second · {} min left · {} sent",
        s.rate_hz, minutes, s.frames
    );
    if s.guests.is_empty() {
        line.push_str(" · no one else can operate it");
    } else {
        let names: Vec<&str> = s
            .guests
            .iter()
            .map(|k| {
                people
                    .iter()
                    .find(|p| &p.key == k)
                    .map_or("a guest who left", |p| &*p.name)
            })
            .collect();
        line.push_str(&format!(" · operated by {}", names.join(", ")));
    }
    let dropped = guests::dropped();
    if dropped > 0 {
        line.push_str(&format!(" · {dropped} guest events dropped"));
    }
    line
}

fn selected<H: Host>(stage: &Stage<H>, programs: &Programs) -> Vec<Target> {
    let shares = stage.guest_shares();
    let people = guests::people().unwrap_or_default();
    let now = lince_stage::time::now_ns();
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
            let guests = match placed {
                Placed::Window(window) => {
                    let share = shares.iter().find(|s| s.window == window);
                    Some(Guests {
                        shared: share.is_some(),
                        line: guest_line(share, &people, now).into(),
                        people: people
                            .iter()
                            .map(|p| {
                                let granted = share.is_some_and(|s| s.guests.contains(&p.key));
                                (p.key.clone(), p.name.clone(), granted)
                            })
                            .collect(),
                    })
                }
                Placed::Item(_) => None,
            };
            Some(Target {
                placed,
                pid,
                surface,
                workspace: placements.workspace[row as usize],
                allowed,
                title: placements.summary_title[row as usize]
                    .clone()
                    .unwrap_or_else(|| format!("{placed:?}").into()),
                guests,
            })
        })
        .collect()
}

pub fn apply<H: Host>(stage: &mut Stage<H>, programs: Option<&mut Programs>, job: Job) {
    let Some((state,status))=job.page else {
        // A behavior can only withdraw a session. It never needs a list of
        // selected windows, their titles, or the people using a shared window.
        let Change::Stop(target)=job.op else {return;};
        let Some(programs)=programs.filter(|p| !p.locked()) else {return;};
        programs.stop_capture(&target);
        let current=programs.sharing();
        job.poster.post(move |w|publish(w,current));
        return;
    };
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
        Change::Share(t, on) if targets.contains(&t) => share(stage, &t, on),
        Change::Operate(t, guest, on) if targets.contains(&t) => operate(stage, &t, &guest, on),
        Change::Set(_, _) | Change::Share(..) | Change::Operate(..) => {
            Err("The selection or capture setting changed. Refresh before applying.")
        }
    };
    programs.publish_shared(stage);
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

/// Grants (`on`) or revokes window `t`'s guest media: its pictures alone become the call's screen
/// source. The local capture setting is not touched.
fn share<H: Host>(
    stage: &mut Stage<H>,
    t: &Target,
    on: bool,
) -> Result<&'static str, &'static str> {
    let Placed::Window(window) = t.placed else {
        return Err("Only a program window can be shared with call guests");
    };
    if !on {
        stage.revoke_guest_media(window);
        if guests::shared().is_some_and(|s| s.window == window) {
            guests::set_shared(None);
        }
        return Ok("Stopped sharing with call guests. They no longer see or operate this window.");
    }
    if guests::people().is_none() {
        return Err("Join a call to share this window with its guests");
    }
    if guests::shared().is_some_and(|s| s.window != window) {
        return Err("Another window is shared with call guests. Stop sharing it first.");
    }
    let feed = GuestFeed::new();
    match stage.grant_guest_media(
        window,
        feed.clone(),
        guests::SHARE_RATE_HZ,
        guests::SHARE_SECONDS * NS_PER_SEC,
    ) {
        Ok(rate_hz) => {
            guests::set_shared(Some(guests::Shared {
                window,
                title: t.title.clone(),
                feed,
                rate_hz,
                expires_at: unix_now() + guests::SHARE_SECONDS,
                controllers: Vec::new(),
            }));
            Ok(
                "Shared with call guests. They see this window only, and it takes no input from them until you let someone operate it.",
            )
        }
        Err(_) => Err("This window is no longer shown"),
    }
}

/// Grants (`on`) or revokes call participant `guest`'s input on shared window `t`.
fn operate<H: Host>(
    stage: &mut Stage<H>,
    t: &Target,
    guest: &Arc<str>,
    on: bool,
) -> Result<&'static str, &'static str> {
    let Placed::Window(window) = t.placed else {
        return Err("Only a program window can be operated by call guests");
    };
    let Some(mut shared) = guests::shared().filter(|s| s.window == window) else {
        return Err("Share this window with call guests first");
    };
    if !on {
        stage.revoke_guest_input(window, guest);
        shared.controllers.retain(|k| k != guest);
        guests::set_shared(Some(shared));
        return Ok("This guest can no longer operate the window");
    }
    if !guests::people().is_some_and(|people| people.iter().any(|p| &p.key == guest)) {
        return Err("This guest has left the call");
    }
    match stage.grant_guest_input(window, guest) {
        Ok(()) => {
            if !shared.controllers.contains(guest) {
                shared.controllers.push(guest.clone());
            }
            guests::set_shared(Some(shared));
            Ok(
                "This guest can operate the window while it has your focus. Your own input always comes first.",
            )
        }
        Err(GuestError::TooManyGuests) => Err("At most five guests can operate one window"),
        Err(GuestError::NotShared) => Err("Share this window with call guests first"),
        Err(_) => Err("This guest cannot be given input"),
    }
}
