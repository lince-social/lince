use crate::actions::InsightAction;
use crate::queries::{self, Availability, Info, InsightQuery, Line, Phase, SyncSummary};
use crate::rows;
use lince_content::bus::{RecordId, SubId};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, BODY, DANGER, INK, MUTED, SMALL};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub const OPEN_LABORATORY: &str = "open-laboratory";
pub const RESTART_FOR_UPDATE: &str = "restart-for-update";

pub const NOT_CONNECTED: &str = "The Cell information service is not connected.";
pub const PARK_WAITS: &str = "Log out of Park before installing an update that restarts Lince.";
pub const CHECKS_DISABLED: &str = "Checks disabled by LINCE_UPDATE_CHECK.";
pub const SYNC: &str = "Sync activity";
pub const SYNC_LOADING: &str = "Loading sync activity…";
pub const NO_HISTORY: &str = "No recent sync activity.";
pub const MORE_PENDING: &str = "Only the first pending items are shown.";

pub struct State {
    sub: SubId,
    sync_sub: SubId,
    holders: Rc<Cell<u32>>,
    awaiting_install: Cell<bool>,
    sync_holders: Rc<Cell<u32>>,
    park: Signal<bool>,
    refused: Signal<Arc<str>>,
    automatic: Signal<Option<bool>>,
    pages: Signal<u32>,
    sync_refused: Signal<Arc<str>>,
    keep_days: Signal<Option<u64>>,
    history: Signal<Option<bool>>,
}

impl State {
    pub fn new(w: &mut World) -> State {
        State {
            sub: w.own_sub(),
            sync_sub: w.own_sub(),
            holders: Rc::default(),
            awaiting_install: Cell::new(false),
            sync_holders: Rc::default(),
            park: w.signal(false),
            refused: w.signal(Arc::from("")),
            automatic: w.signal(None),
            pages: w.signal(1),
            sync_refused: w.signal(Arc::from("")),
            keep_days: w.signal(None),
            history: w.signal(None),
        }
    }

    pub fn set_park(&self, w: &mut World, on: bool) {
        w.set(self.park, on);
    }
}

pub fn build_lines(i: &Info) -> Vec<Arc<str>> {
    let or = |v: &Option<Arc<str>>, none: &str| v.as_deref().unwrap_or(none).to_string();
    let commit = if &*i.revision == "unknown" {
        "Unstamped build — updates cannot be compared"
    } else {
        &*i.revision
    };
    vec![
        format!("Version: {}", i.version).into(),
        format!("Commit: {commit}").into(),
        format!(
            "Port / address: {}",
            or(&i.address, "Not listening for browser connections")
        )
        .into(),
        format!("Lince directory: {}", i.directory).into(),
        format!("Program: {}", i.executable).into(),
        format!(
            "Last updated (file date): {}",
            or(&i.last_updated, "Unknown")
        )
        .into(),
        format!("Last checked: {}", or(&i.last_checked, "Not checked yet")).into(),
    ]
}

pub fn status(i: &Info, park: bool) -> &'static str {
    match i.phase {
        Phase::Checking => "Checking for updates…",
        Phase::Downloading => "Downloading and verifying the update…",
        Phase::Installed if park => {
            "Update installed. Log out of Park to use it in your next session."
        }
        Phase::Installed => "Update installed. Restarting after your work is saved…",
        Phase::Idle => match i.availability {
            Some(Availability::UpToDate) => "Lince is up to date.",
            Some(Availability::Unstamped) => {
                "This build has no commit stamp, so it cannot be compared."
            }
            Some(Availability::Available) => "An update is available.",
            None => "Check for a published update.",
        },
    }
}

pub fn details(i: &Info) -> Vec<(Arc<str>, bool)> {
    let mut out: Vec<(Arc<str>, bool)> = Vec::new();
    if i.availability == Some(Availability::Available) {
        out.push((
            format!("Available: {} ({})", i.new_version, i.new_revision).into(),
            false,
        ));
    }
    if !i.note.is_empty() {
        out.push((i.note.clone(), false));
    }
    if let Some(e) = &i.error {
        out.push((e.clone(), true));
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Restart,
    ParkWaits,
    Download,
    Check,
    Automatic,
    ChecksDisabled,
}

pub struct PrepareUpdate(pub Rc<dyn Fn(&mut World,Option<Control>,&Info)->Result<(),String>>);

pub fn controls(i: &Info, park: bool) -> Vec<Control> {
    let busy = matches!(i.phase, Phase::Checking | Phase::Downloading);
    let installed = i.phase == Phase::Installed;
    let mut out = Vec::new();
    if installed && !park {
        out.push(Control::Restart);
    }
    if i.availability == Some(Availability::Available) && i.can_apply && !busy && !installed {
        out.push(if park {
            Control::ParkWaits
        } else {
            Control::Download
        });
    }
    if !i.checks_enabled {
        out.push(Control::ChecksDisabled);
        return out;
    }
    if !busy && !installed {
        out.push(Control::Check);
    }
    if !i.server {
        out.push(Control::Automatic);
    }
    out
}

fn info(w: &mut World, sub: SubId) -> Option<Rc<Info>> {
    rows::read(w, sub)
        .iter()
        .find(|r| &*r.kind == queries::INFORMATION)
        .map(|r| Rc::new(Info::from_json(&r.data)))
}

fn live(w: &mut World, n: NodeIdx, name: &str) {
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(name.into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
}

fn await_install(w: &mut World, st: Rc<State>) {
    if st.awaiting_install.replace(true) {
        return;
    }
    let root = w.rt.root();
    let scope = w.new_scope_in(root);
    w.within(scope, |w| {
        let sub = st.sub;
        rows::hold(w, sub, &st.holders, |_| {
            InsightQuery::Information.to_query()
        });
        w.on_cleanup(move |_| st.awaiting_install.set(false));
        let mut started = false;
        w.effect(move |w| {
            if rows::closed(w, sub).is_some() {
                w.dispose(scope);
                return;
            }
            let Some(i) = info(w, sub) else { return };
            if i.connected && i.phase == Phase::Installed {
                let event = w.rt.event_name(RESTART_FOR_UPDATE);
                w.emit(root, event, Rc::new(()));
            } else if i.connected && i.error.is_none() {
                if i.phase == Phase::Downloading {
                    started = true;
                    return;
                }
                if !started {
                    return;
                }
            }
            w.dispose(scope);
        });
    });
}

fn update(w: &mut World, st: &Rc<State>, action: InsightAction) {
    let download = matches!(action, InsightAction::DownloadUpdate);
    w.set(st.refused, Arc::from(""));
    let id = w.action(None, &action.to_json());
    let st = st.clone();
    w.on_receipt(id, move |w, result| {
        if let Err(why) = result {
            if w.rt.signal_alive(st.refused.id) {
                w.set(st.automatic, None);
                w.set(st.refused, why);
            }
        } else if download {
            await_install(w, st);
        }
    });
}

fn action_button(
    w: &mut World,
    parent: NodeIdx,
    name: Option<&str>,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    use lince_content::style::Visual;
    let b = w.bound_label(
        parent,
        LayoutStyle::default()
            .w(lince_content::style::Sizing::Fill(1.0))
            .pad_xy(10.0, 7.0),
        look::text(look::SUBTITLE, INK),
        label,
    );
    w.set_visual(
        b,
        Visual {
            fill: look::PANEL,
            border_colour: look::ACCENT,
            border: look::EDGE,
            radius: look::RADIUS,
            shadow: None,
        },
    );
    look::make_button(w, b, name.map(Arc::from), f);
    b
}

fn action(w: &mut World, parent: NodeIdx, name: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let label: Arc<str> = Arc::from(name);
    action_button(w, parent, Some(name), move |_| label.clone(), f)
}

pub fn page(w: &mut World, st: &Rc<State>, page: NodeIdx) {
    rows::hold(w, st.sub, &st.holders, |_| {
        InsightQuery::Information.to_query()
    });
    let scope = w.current_scope();
    let laboratory = w.rt.event_name(OPEN_LABORATORY);
    action(w, page, look::tr(look::Tr::Laboratory), move |w| {
        w.emit(scope, laboratory, Rc::new(()));
        w.report_operation(0, "inspect the Laboratory");
    });
    let sub = st.sub;
    let info = w.memo(move |w| info(w, sub));
    let st1 = st.clone();
    w.effect(move |w| {
        let Some(i) = w.read(info) else { return };
        let pressed = w.untrack(|w| w.get(st1.automatic));
        if pressed.is_some_and(|on| on == i.automatic || i.error.is_some()) {
            w.set(st1.automatic, None);
        }
    });
    let build = look::column(w, page, 2.0);
    look::keyed(
        w,
        build,
        move |w| match w.read(info) {
            Some(i) if i.connected => build_lines(&i),
            Some(_) => vec![Arc::from(NOT_CONNECTED)],
            None => Vec::new(),
        },
        |w, parent, line: &Arc<str>| look::paragraph(w, parent, BODY, INK, line),
    );
    let st1 = st.clone();
    let line = w.bound_label(
        page,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(look::SUBTITLE, INK),
        move |w| {
            let park = w.get(st1.park);
            w.read(info)
                .filter(|i| i.connected)
                .map(|i| Arc::from(status(&i, park)))
                .unwrap_or_default()
        },
    );
    live(w, line, "Update status");
    let st1 = st.clone();
    let under = look::column(w, page, 2.0);
    look::keyed(
        w,
        under,
        move |w| {
            let mut lines = w
                .read(info)
                .filter(|i| i.connected)
                .map(|i| details(&i))
                .unwrap_or_default();
            let refused = w.get(st1.refused);
            if !refused.is_empty() {
                lines.push((refused, true));
            }
            lines
        },
        |w, parent, (line, error): &(Arc<str>, bool)| {
            let n = look::paragraph(w, parent, BODY, if *error { DANGER } else { MUTED }, line);
            if *error {
                live(w, n, line);
            }
            n
        },
    );
    update_controls(w,st,page,info);
    sync_activity(w, st, page, SyncView::All);
}

pub fn update_controls(w:&mut World,st:&Rc<State>,page:NodeIdx,
    info:lince_content::reactive::Memo<Option<Rc<Info>>>) {
    let actions = look::column(w, page, 10.0);
    w.part_key(actions,"geist-authority");
    let (st1, st2) = (st.clone(), st.clone());
    look::keyed(
        w,
        actions,
        move |w| {
            let park = w.get(st1.park);
            w.read(info)
                .filter(|i| i.connected)
                .map(|i| controls(&i, park))
                .unwrap_or_default()
        },
        move |w, parent, control: &Control| {
            let st = st2.clone();
            match control {
                Control::Restart => {
                    let (scope, restart) = (w.current_scope(), w.rt.event_name(RESTART_FOR_UPDATE));
                    action(w, parent, "Save and restart", move |w| {
                        w.emit(scope, restart, Rc::new(()))
                    })
                }
                Control::ParkWaits => look::label(w, parent, BODY, MUTED, PARK_WAITS),
                Control::ChecksDisabled => look::label(w, parent, BODY, MUTED, CHECKS_DISABLED),
                Control::Download => {
                    action(w, parent, look::tr(look::Tr::DownloadRestart), move |w| {
                        update(w, &st, InsightAction::DownloadUpdate)
                    })
                }
                Control::Check => action(w, parent, look::tr(look::Tr::CheckUpdates), move |w| {
                    update(w, &st, InsightAction::CheckUpdates)
                }),
                Control::Automatic => {
                    let st1 = st.clone();
                    let shown = move |w: &mut World| {
                        w.get(st1.automatic)
                            .unwrap_or_else(|| w.read(info).is_some_and(|i| i.automatic))
                    };
                    let now = shown.clone();
                    action_button(
                        w,
                        parent,
                        None,
                        move |w| {
                            Arc::from(if shown(w) {
                                "Automatic updates: On"
                            } else {
                                "Automatic updates: Off"
                            })
                        },
                        move |w| {
                            let on = !w.untrack(|w| now(w));
                            w.set(st.automatic, Some(on));
                            update(w, &st, InsightAction::AutomaticUpdates { on });
                        },
                    )
                }
            }
        },
    );
    if w.ext::<PrepareUpdate>().is_none() {return;}
    let permission=look::column(w,page,5.0);
    w.part_key(permission,"geist-authority");
    let expanded=w.signal(false);
    action(w,permission,"One-time update permission",move |w|{
        let show=!w.get(expanded);
        w.set(expanded,show);
    });
    let reason=w.signal(Arc::<str>::from(""));
    let st1=st.clone();
    let choices=look::column(w,permission,4.0);
    look::keyed(w,choices,move |w|{
        if !w.get(expanded) {return Vec::new();}
        let park=w.get(st1.park);
        let Some(i)=w.read(info).filter(|i|i.connected) else {return Vec::new();};
        let mut rows=controls(&i,park).into_iter().filter_map(|c|{
            let label=match c {
                Control::Restart=>"Allow Geist to save and restart once",
                Control::Check if i.phase==Phase::Idle && (i.server || i.automatic)=>
                    "Allow one check and automatic installation",
                Control::Check if i.phase==Phase::Idle=>"Allow one check for updates",
                Control::Download if i.phase==Phase::Idle=>"Allow one installation of the shown update",
                Control::Automatic if i.phase==Phase::Idle && i.automatic=>"Allow turning off automatic updates",
                Control::Automatic if i.phase==Phase::Idle=>"Allow automatic updates and installation",
                _=>return None,
            };
            Some((Some(c),label))
        }).collect::<Vec<_>>();
        rows.push((None,"Cancel update permission"));
        rows
    },move |w,parent,(control,label):&(Option<Control>,&'static str)|{
        let choice=*control;
        action(w,parent,label,move |w|{
            let Some(host)=w.ext::<PrepareUpdate>() else {return;};
            let Some(i)=w.read(info) else {return;};
            let text=match (host.0)(w,choice,&i) {
                Ok(()) if choice.is_some()=> "Permission lasts up to 60 seconds. Keep this page open for review.".into(),
                Ok(())=>"Permission cancelled.".into(),
                Err(e)=>e,
            };
            w.set(reason,Arc::from(text));
        })
    });
    w.bound_label(permission,LayoutStyle::default().w(Sizing::Fill(1.0)),look::text(SMALL,MUTED),
        move |w|w.get(reason));
}

pub fn summary_line(s: &SyncSummary) -> String {
    format!(
        "{} running · {} waiting to send · {} waiting to apply · {} need attention",
        s.running, s.outgoing, s.incoming, s.held
    )
}

pub fn limits_line(seconds: u64, entries: u64) -> String {
    format!(
        "History limits: {} days, up to {entries} entries. Pending work is kept separately.",
        seconds / 86_400
    )
}

fn sync(w: &mut World, st: &Rc<State>, action: InsightAction) {
    w.set(st.sync_refused, Arc::from(""));
    let id = w.action(None, &action.to_json());
    let st = st.clone();
    w.on_receipt(id, move |w, result| {
        if let Err(why) = result {
            w.set(st.keep_days, None);
            w.set(st.history, None);
            w.set(st.sync_refused, why);
        }
        if st.sync_holders.get() > 0 {
            let pages = w.untrack(|w| w.get(st.pages));
            rows::open(w, st.sync_sub, InsightQuery::Sync { pages }.to_query());
        }
    });
}

type Entry = (RecordId, Arc<str>, Arc<str>);

fn entries(all: &[rows::Row], kind: &str) -> Vec<Entry> {
    all.iter()
        .filter(|r| &*r.kind == kind)
        .map(|r| {
            let l = Line::from_json(&r.data);
            (r.id, l.text, l.detail)
        })
        .collect()
}

fn entry(w: &mut World, parent: NodeIdx, (_, text, detail): &Entry) -> NodeIdx {
    if detail.is_empty() {
        return look::paragraph(w, parent, BODY, INK, text);
    }
    let col = look::column(w, parent, 0.0);
    look::paragraph(w, col, BODY, INK, text);
    look::paragraph(w, col, SMALL, MUTED, detail);
    col
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SyncView {
    All,
    Activity,
    Settings,
}

pub fn sync_activity(w: &mut World, st: &Rc<State>, parent: NodeIdx, view: SyncView) {
    let st0 = st.clone();
    rows::hold(w, st.sync_sub, &st.sync_holders, move |w| {
        InsightQuery::Sync {
            pages: w.untrack(|w| w.get(st0.pages)),
        }
        .to_query()
    });
    w.keep_rows_on_reissue(st.sync_sub);
    let sub = st.sync_sub;
    let all = w.memo(move |w| Rc::new(rows::read(w, sub)));
    let summary = w.memo(move |w| {
        w.read(all)
            .iter()
            .find(|r| &*r.kind == queries::SUMMARY)
            .map(|r| Rc::new(SyncSummary::from_json(&r.data)))
    });
    let st1 = st.clone();
    w.effect(move |w| {
        let Some(s) = w.read(summary) else { return };
        let (days, on) = w.untrack(|w| (w.get(st1.keep_days), w.get(st1.history)));
        if days == Some(s.seconds / 86_400) {
            w.set(st1.keep_days, None);
        }
        if on == Some(s.enabled) {
            w.set(st1.history, None);
        }
    });
    if view == SyncView::All {
        look::heading(w, parent, SYNC);
    }
    if view == SyncView::Settings {
        look::label(w, parent, look::SECTION, INK, "Sync history");
    }
    let st1 = st.clone();
    let error = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(BODY, DANGER),
        move |w| {
            let refused = w.get(st1.sync_refused);
            if refused.is_empty() {
                rows::closed(w, sub).unwrap_or_default()
            } else {
                refused
            }
        },
    );
    live(w, error, "Sync error");
    let st1 = st.clone();
    let head = look::column(w, parent, 2.0);
    look::keyed(
        w,
        head,
        move |w| match w.read(summary) {
            None => vec![Arc::from(SYNC_LOADING)],
            Some(s) => {
                let days = w.get(st1.keep_days).map_or(s.seconds, |d| d * 86_400);
                vec![
                    Arc::from(summary_line(&s)),
                    Arc::from(limits_line(days, s.entries)),
                ]
            }
        },
        |w, parent, line: &Arc<str>| look::paragraph(w, parent, BODY, INK, line),
    );
    if view != SyncView::Activity {
        let (st1, st2) = (st.clone(), st.clone());
        let stored = move |w: &mut World| {
            w.get(st1.history)
                .or_else(|| w.read(summary).map(|s| s.enabled))
        };
        let now = stored.clone();
        let history = action_button(
            w,
            parent,
            None,
            move |w| match stored(w) {
                Some(true) => "Save sync history: on".into(),
                Some(false) => "Save sync history: off".into(),
                None => "Save sync history: …".into(),
            },
            move |w| {
                let Some(on) = w.untrack(|w| now(w)) else {
                    return;
                };
                w.set(st2.history, Some(!on));
                sync(w, &st2, InsightAction::SyncHistory { on: !on });
            },
        );
        w.part_key(history, "geist-authority");
        let failed = look::column(w, parent, 0.0);
        look::keyed(
            w,
            failed,
            move |w| {
                w.read(summary)
                    .and_then(|s| {
                        s.history_error
                            .as_ref()
                            .map(|e| Arc::<str>::from(format!("History could not be saved: {e}")))
                    })
                    .into_iter()
                    .collect()
            },
            |w, parent, line: &Arc<str>| look::paragraph(w, parent, BODY, DANGER, line),
        );
        let buttons = look::column(w, parent, 8.0);
        w.part_key(buttons, "geist-authority");
        for days in [1u32, 7, 30] {
            let st = st.clone();
            action(
                w,
                buttons,
                &format!("Keep {days} day{}", if days == 1 { "" } else { "s" }),
                move |w| {
                    w.set(st.keep_days, Some(u64::from(days)));
                    sync(w, &st, InsightAction::SyncKeep { days });
                },
            );
        }
        let st1 = st.clone();
        action(w, buttons, "Clear recent history", move |w| {
            sync(w, &st1, InsightAction::SyncClear)
        });
    }
    if view == SyncView::Settings {
        return;
    }
    let lists = look::column(w, parent, 2.0);
    look::keyed(
        w,
        lists,
        move |w| {
            let all = w.read(all);
            let Some(s) = w.read(summary) else {
                return Vec::new();
            };
            let mut out = entries(&all, queries::QUEUE);
            out.extend(entries(&all, queries::PENDING));
            if s.more_pending {
                out.push((RecordId::MAX, Arc::from(MORE_PENDING), Arc::from("")));
            }
            let history = entries(&all, queries::HISTORY);
            if history.is_empty() {
                out.push((RecordId::MAX - 1, Arc::from(NO_HISTORY), Arc::from("")));
            }
            out.extend(history);
            out
        },
        entry,
    );
    let older = look::column(w, parent, 0.0);
    let st1 = st.clone();
    look::keyed(
        w,
        older,
        move |w| {
            if w.read(summary).is_some_and(|s| s.more_history) {
                vec![()]
            } else {
                Vec::new()
            }
        },
        move |w, parent, _: &()| {
            let st = st1.clone();
            action(w, parent, "Show older activity", move |w| {
                let pages = (w.untrack(|w| w.get(st.pages)) + 1).min(queries::MAX_PAGES);
                w.set(st.pages, pages);
                rows::open(w, st.sync_sub, InsightQuery::Sync { pages }.to_query());
            })
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Info {
        Info {
            connected: true,
            version: "0.7.0".into(),
            revision: "unknown".into(),
            directory: "/data/lince".into(),
            executable: "/bin/lince".into(),
            checks_enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_requested_install_outlives_its_page_and_restarts_once() {
        use lince_content::bus::{Body, Envelope, FieldCatalogue, Row, Snapshot, Value};
        let (mut c, _block) = lince_content::harness::headless_content(Default::default()).unwrap();
        let w = &mut c.w;
        w.schema = FieldCatalogue::new(&[("insight_kind", 1), ("insight_data", 2)]);
        let st = Rc::new(State::new(w));
        let restarts = Rc::new(Cell::new(0));
        let count = restarts.clone();
        let event = w.rt.event_name(RESTART_FOR_UPDATE);
        w.listen(event, move |_, _| count.set(count.get() + 1));
        let page = w.new_scope_in(w.rt.root());
        w.within(page, |w| {
            rows::hold(w, st.sub, &st.holders, |_| {
                InsightQuery::Information.to_query()
            });
            await_install(w, st.clone());
            await_install(w, st.clone());
        });
        w.dispose(page);
        assert_eq!(st.holders.get(), 1);
        for (rev, phase) in [(1, Phase::Downloading), (2, Phase::Installed)] {
            let i = Info { phase, ..base() };
            let row = Row {
                key: 7,
                record: 7,
                rev,
                values: [
                    (1, Value::Text(queries::INFORMATION.into())),
                    (2, Value::Text(i.to_json().to_string().into())),
                ]
                .into_iter()
                .collect(),
            };
            w.apply_envelope(&Envelope {
                stamp: 0,
                body: Body::Snapshot(Box::new(Snapshot {
                    sub: st.sub,
                    rev,
                    total: 1,
                    keys: Arc::from([7]),
                    window: 0..1,
                    rows: Arc::from([row]),
                })),
            });
            w.flush();
            assert_eq!(restarts.get(), rev - 1);
        }
        assert_eq!(st.holders.get(), 0);
        assert!(!w.store.subs.contains_key(&st.sub));
    }

    #[test]
    fn the_build_lines_name_what_is_missing() {
        let lines = build_lines(&base());
        assert_eq!(&*lines[0], "Version: 0.7.0");
        assert_eq!(
            &*lines[1], "Commit: Unstamped build — updates cannot be compared",
            "IF6"
        );
        assert_eq!(
            &*lines[2],
            "Port / address: Not listening for browser connections"
        );
        assert_eq!(&*lines[5], "Last updated (file date): Unknown");
        assert_eq!(&*lines[6], "Last checked: Not checked yet");
    }

    #[test]
    fn only_the_supported_actions_are_offered() {
        let mut i = base();
        assert_eq!(
            controls(&i, false),
            [Control::Check, Control::Automatic],
            "IF13, IF14"
        );
        i.availability = Some(Availability::Available);
        i.can_apply = true;
        assert_eq!(
            controls(&i, false),
            [Control::Download, Control::Check, Control::Automatic],
            "IF15, IF49"
        );
        assert_eq!(
            controls(&i, true),
            [Control::ParkWaits, Control::Check, Control::Automatic],
            "IF16"
        );
        i.phase = Phase::Downloading;
        assert_eq!(
            controls(&i, false),
            [Control::Automatic],
            "IF49: neither while downloading"
        );
        assert_eq!(status(&i, false), "Downloading and verifying the update…");
        i.phase = Phase::Installed;
        assert_eq!(
            controls(&i, false),
            [Control::Restart, Control::Automatic],
            "IF18"
        );
        assert_eq!(controls(&i, true), [Control::Automatic], "IF20");
        assert_eq!(
            status(&i, true),
            "Update installed. Log out of Park to use it in your next session."
        );
        i.phase = Phase::Idle;
        i.checks_enabled = false;
        assert_eq!(
            controls(&i, false),
            [Control::Download, Control::ChecksDisabled],
            "IF12"
        );
        i.checks_enabled = true;
        i.server = true;
        assert_eq!(
            controls(&i, false),
            [Control::Download, Control::Check],
            "IF14: a server has no toggle"
        );
    }

    #[test]
    fn the_sync_lines_read_as_the_product_writes_them() {
        let s = SyncSummary {
            running: 0,
            outgoing: 3,
            incoming: 0,
            held: 1,
            seconds: 7 * 86_400 + 5,
            entries: 1000,
            ..Default::default()
        };
        assert_eq!(
            summary_line(&s),
            "0 running · 3 waiting to send · 0 waiting to apply · 1 need attention",
            "IF51"
        );
        assert_eq!(
            limits_line(s.seconds, s.entries),
            "History limits: 7 days, up to 1000 entries. Pending work is kept separately.",
            "IF29"
        );
    }
}
