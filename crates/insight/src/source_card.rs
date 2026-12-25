use crate::actions::{Control, InsightAction};
use crate::outline;
use crate::runs::{InsightRun, RecordState, RemotePreview};
use crate::source::{OPEN_RECORD_UID, OPEN_RESOURCE, OPEN_SOURCE};
use lince_content::bus::RecordId;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{Live, NodeIdx, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::world::World;
use lince_controls::look::{self, BODY, DANGER, INK, MUTED, SMALL};
use serde_json::Value as J;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub const WORKING: &str = "Working…";
pub const REFRESH: &str = "Refresh state";
pub const APPLY: &str = "Apply declared change";
pub const OPEN: &str = "Open source";
pub const UNREADABLE: &str = "This Record's sources could not be read.";
pub const MAX_ACTIONS: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Remote(RemotePreview),
    Status {
        text: Arc<str>,
        refused: bool,
    },
    Refresh,
    Resource {
        label: Arc<str>,
        resource: Arc<str>,
    },
    Address {
        label: Arc<str>,
        uri: Arc<str>,
    },
    Record {
        label: Arc<str>,
        uid: Arc<str>,
    },
    Quantity {
        label: Arc<str>,
        index: u32,
    },
    Change {
        label: Arc<str>,
        index: u32,
    },
    Offline(Arc<str>),
    Keep {
        label: Arc<str>,
        representation: Option<u32>,
    },
    LocalCopy,
    Interval {
        start: Arc<str>,
        end: Arc<str>,
        representations: Vec<Arc<str>>,
    },
}

pub const OFFLINE: &str = "Available offline";
pub const PARTIAL: &str = "Partial source cached · Keep offline retains the complete file";
pub const REFERENCED: &str = "Referenced source · requested parts are cached when supported";
pub const KEEP: &str = "Download / keep offline";
pub const LOCAL_COPY: &str = "Use local copy…";
pub const INTERVAL_NOTE: &str =
    "Some origins require the complete source before an interval can be retained.";
pub const INTERVAL_REFUSED: &str = "Enter the interval's start and end in seconds.";

pub fn interval_ms(text: &str) -> Option<u64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|s| s.is_finite() && *s >= 0.0 && *s < 1e12)
        .map(|s| (s * 1000.0) as u64)
}

fn index(control: &J) -> Option<u32> {
    control["index"]
        .as_u64()
        .and_then(|i| u32::try_from(i).ok())
}

pub fn rows(data: &J) -> Vec<Row> {
    let mut out = Vec::new();
    let related: &[J] = data["related"].as_array().map_or(&[], Vec::as_slice);
    let quantities: &[J] = data["quantities"].as_array().map_or(&[], Vec::as_slice);
    let actions: &[J] = data["actions"].as_array().map_or(&[], Vec::as_slice);
    if !related.is_empty() || !quantities.is_empty() || !actions.is_empty() {
        out.push(Row::Refresh);
    }
    if let Some(resource) = data["resource"].as_object() {
        let text = |key: &str| {
            resource
                .get(key)
                .and_then(J::as_str)
                .filter(|t| !t.is_empty())
        };
        let title = text("title")
            .map(str::to_string)
            .or_else(|| text("uri").map(outline::link_label))
            .unwrap_or_else(|| look::tr(look::Tr::Source).to_string());
        let label = match text("media_type") {
            Some(media) => format!("{title} · {media}"),
            None => title,
        };
        out.push(Row::Resource {
            label: label.into(),
            resource: data["resource"].to_string().into(),
        });
        let state = if data["local"] == true {
            OFFLINE
        } else if data["cached"]["bytes"]
            .as_u64()
            .is_some_and(|bytes| bytes > 0)
        {
            PARTIAL
        } else {
            REFERENCED
        };
        out.push(Row::Offline(state.into()));
        out.push(Row::Keep {
            label: KEEP.into(),
            representation: None,
        });
        let representations: Vec<Arc<str>> = resource
            .get("representations")
            .and_then(J::as_array)
            .map(|list| {
                list.iter()
                    .map(|r| Arc::from(r["label"].as_str().unwrap_or("")))
                    .collect()
            })
            .unwrap_or_default();
        out.extend(
            representations
                .iter()
                .enumerate()
                .map(|(i, label)| Row::Keep {
                    label: format!("Keep {label} offline").into(),
                    representation: Some(i as u32),
                }),
        );
        out.push(Row::LocalCopy);
        if text("media_type").is_some_and(|media| media.starts_with("video/")) {
            let seconds = |key: &str| {
                resource
                    .get("locator")
                    .and_then(|l| l[key].as_u64())
                    .map(|ms| (ms as f64 / 1000.0).to_string())
            };
            out.push(Row::Interval {
                start: seconds("start_ms")
                    .unwrap_or_else(|| "0".to_string())
                    .into(),
                end: seconds("end_ms").unwrap_or_default().into(),
                representations,
            });
        }
    }
    for r in related {
        let predicate = r["predicate"].as_str().unwrap_or("");
        let arrow = if r["direction"] == "in" { "←" } else { "→" };
        if let Some(uri) = r["uri"].as_str() {
            out.push(Row::Address {
                label: format!("{predicate} {arrow} {}", outline::link_label(uri)).into(),
                uri: uri.into(),
            });
        }
        if let Some(uid) = r["uid"].as_str() {
            out.push(Row::Record {
                label: format!(
                    "{predicate} {arrow} {} ({})",
                    r["title"].as_str().unwrap_or(uid),
                    r["quantity"].as_str().unwrap_or("0")
                )
                .into(),
                uid: uid.into(),
            });
        }
    }
    out.extend(quantities.iter().filter_map(|c| {
        Some(Row::Quantity {
            label: c["label"].as_str()?.into(),
            index: index(c)?,
        })
    }));
    out.extend(actions.iter().take(MAX_ACTIONS).filter_map(|c| {
        Some(Row::Change {
            label: c["label"]
                .as_str()
                .filter(|l| !l.is_empty())
                .unwrap_or(APPLY)
                .into(),
            index: index(c)?,
        })
    }));
    out
}

struct Kept {
    scope: ScopeId,
    record: RecordId,
    data: Signal<Option<Rc<J>>>,
    remote: Signal<Option<RemotePreview>>,
    status: Signal<(Arc<str>, bool)>,
    run: Cell<Option<ScopeId>>,
}

fn plain(reason: &str) -> &str {
    ["invalid-input: ", "forbidden: ", "conflict: ", "store: "]
        .iter()
        .find_map(|p| reason.strip_prefix(p))
        .unwrap_or(reason)
}

fn say(w: &mut World, k: &Kept, text: &str, refused: bool) {
    w.set(k.status, (Arc::from(text), refused));
}

fn ask(w: &mut World, k: &Rc<Kept>) {
    if let Some(previous) = k.run.take() {
        w.dispose(previous);
    }
    let id = w.run(None, Some(k.record), &InsightRun::RecordState.spec());
    let scope = w.new_scope_in(k.scope);
    k.run.set(Some(scope));
    let watching = k.clone();
    w.within(scope, |w| {
        w.on_cleanup(move |w| w.forget_run(id));
        w.effect(move |w| {
            let Some(RunState::Running(progress)) = w.run_state(id) else {
                return;
            };
            if let Some(preview) = progress
                .partial
                .as_ref()
                .and_then(|p| p.get::<RemotePreview>())
            {
                w.set(watching.remote, Some(preview.clone()));
                say(w, &watching, "", false);
            }
        });
    });
    let k = k.clone();
    w.on_run_end(id, move |w, state| {
        if k.run.get() != Some(scope) || !w.rt.scope_alive(k.scope) {
            return;
        }
        k.run.set(None);
        w.dispose(scope);
        w.set(k.remote, None);
        match state {
            RunState::Done(Some(reply)) => match reply.get::<RecordState>() {
                Some(answer) => {
                    w.set_always(k.data, Some(Rc::new(answer.0.clone())));
                    if !w.untrack(|w| w.get(k.status)).1 {
                        say(w, &k, "", false);
                    }
                }
                None => say(w, &k, UNREADABLE, true),
            },
            RunState::Failed(why) => {
                w.set(k.data, None);
                say(w, &k, plain(why), true);
            }
            _ => say(w, &k, "", false),
        }
    });
}

fn keep(w: &mut World, k: &Rc<Kept>, run: InsightRun) {
    say(w, k, WORKING, false);
    let id = w.run(None, Some(k.record), &run.spec());
    let k = k.clone();
    w.on_run_end(id, move |w, state| {
        if !w.rt.scope_alive(k.scope) {
            return;
        }
        match state {
            RunState::Failed(why) => say(w, &k, plain(why), true),
            _ => {
                say(w, &k, "", false);
                ask(w, &k);
            }
        }
    });
}

fn apply(w: &mut World, k: &Rc<Kept>, control: Control) {
    let Some(uid) = w
        .untrack(|w| w.get(k.data))
        .and_then(|d| d["record"].as_str().map(Arc::<str>::from))
    else {
        return;
    };
    say(w, k, "", false);
    let id = w.action(
        Some(k.record),
        &InsightAction::RecordControl {
            record: uid,
            control,
        }
        .to_json(),
    );
    let k = k.clone();
    w.on_receipt(id, move |w, result| {
        if !w.rt.scope_alive(k.scope) {
            return;
        }
        match result {
            Ok(_) => ask(w, &k),
            Err(why) => say(w, &k, plain(&why), true),
        }
    });
}

fn emit(w: &mut World, scope: ScopeId, event: &str, payload: Arc<str>) {
    let name = w.rt.event_name(event);
    w.emit(scope, name, Rc::new(payload));
}

fn build(w: &mut World, k: &Rc<Kept>, parent: NodeIdx, row: &Row) -> NodeIdx {
    let (k, scope) = (k.clone(), k.scope);
    match row.clone() {
        Row::Remote(preview) => {
            let col = look::column(w, parent, 4.0);
            look::label(w, col, BODY, INK, &preview.label);
            if let Some(bytes) = preview.picture {
                crate::preview::picture(w, col, preview.label, bytes);
            }
            col
        }
        Row::Status { text, refused } => {
            let n = look::paragraph(
                w,
                parent,
                SMALL,
                if refused { DANGER } else { MUTED },
                &text,
            );
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    name: Some(text),
                    live: Some(Live::Polite),
                    ..Default::default()
                },
            );
            n
        }
        Row::Refresh => look::button(w, parent, REFRESH, move |w| ask(w, &k)),
        Row::Resource { label, resource } => {
            let line = look::row(w, parent, 8.0);
            look::label(w, line, BODY, INK, &label);
            if let Some(host) = w.ext::<lince_component_hosts::EmbeddedResource>() {
                (host.0)(w, parent, &resource);
            } else {
                crate::preview::resource_preview(w, parent, &resource);
            }
            look::button(w, line, OPEN, move |w| {
                emit(w, scope, OPEN_RESOURCE, resource.clone())
            });
            line
        }
        Row::Address { label, uri } => {
            let tip = uri.clone();
            let n = look::button(w, parent, &label, move |w| {
                emit(w, scope, OPEN_SOURCE, uri.clone())
            });
            look::tip(w, n, &tip, false);
            n
        }
        Row::Record { label, uid } => look::button(w, parent, &label, move |w| {
            emit(w, scope, OPEN_RECORD_UID, uid.clone())
        }),
        Row::Quantity { label, index } => {
            let button=look::button(w,parent,&label,move |w|apply(w,&k,Control::Quantity(index)));
            w.part_key(button,"geist-authority");
            button
        }
        Row::Change { label, index } => {
            let button=look::button(w,parent,&label,move |w|apply(w,&k,Control::Action(index)));
            w.part_key(button,"geist-authority");
            button
        }
        Row::Offline(text) => look::paragraph(w, parent, SMALL, MUTED, &text),
        Row::Keep {
            label,
            representation,
        } => look::button(w, parent, &label, move |w| {
            keep(w, &k, InsightRun::KeepOffline { representation })
        }),
        Row::LocalCopy => {
            let col = look::column(w, parent, 4.0);
            let open = w.signal(false);
            look::button(w, col, LOCAL_COPY, move |w| w.set(open, true));
            look::keyed(
                w,
                col,
                move |w| w.get(open).then_some(()).into_iter().collect(),
                move |w, parent, _: &()| {
                    let form = look::column(w, parent, 4.0);
                    look::label(w, form, SMALL, MUTED, "Existing local file");
                    let field = look::input(
                        w,
                        form,
                        lince_content::style::LayoutStyle::default()
                            .w(lince_content::style::Sizing::Fill(1.0)),
                        "Existing local file",
                        "",
                        4_096,
                    );
                    let k = k.clone();
                    look::button(w, form, "Register this file", move |w| {
                        let path: Arc<str> = w.field_text(field).unwrap_or("").into();
                        keep(w, &k, InsightRun::RegisterCopy { path });
                    });
                    form
                },
            );
            col
        }
        Row::Interval {
            start,
            end,
            representations,
        } => {
            let col = look::column(w, parent, 4.0);
            let fill = || {
                lince_content::style::LayoutStyle::default()
                    .w(lince_content::style::Sizing::Fill(1.0))
            };
            look::label(w, col, SMALL, MUTED, "Interval start (seconds)");
            let from = look::input(w, col, fill(), "Interval start (seconds)", &start, 32);
            look::label(w, col, SMALL, MUTED, "Interval end (seconds)");
            let to = look::input(w, col, fill(), "Interval end (seconds)", &end, 32);
            let line = look::row(w, col, 8.0);
            let labels = std::iter::once((Arc::<str>::from("Keep interval"), None)).chain(
                representations.iter().enumerate().map(|(i, label)| {
                    (
                        Arc::<str>::from(format!("Keep {label} interval")),
                        Some(i as u32),
                    )
                }),
            );
            for (label, representation) in labels {
                let k = k.clone();
                look::button(w, line, &label, move |w| {
                    let ends = (
                        interval_ms(w.field_text(from).unwrap_or("")),
                        interval_ms(w.field_text(to).unwrap_or("")),
                    );
                    match ends {
                        (Some(start_ms), Some(end_ms)) => keep(
                            w,
                            &k,
                            InsightRun::KeepInterval {
                                start_ms,
                                end_ms,
                                representation,
                            },
                        ),
                        _ => say(w, &k, INTERVAL_REFUSED, true),
                    }
                });
            }
            look::paragraph(w, col, SMALL, MUTED, INTERVAL_NOTE);
            col
        }
    }
}

pub fn card(w: &mut World, parent: NodeIdx, record: RecordId) {
    let col = look::column(w, parent, 4.0);
    let (data, status) = (w.signal(None), w.signal((Arc::<str>::from(WORKING), false)));
    let remote = w.signal(None);
    let k = Rc::new(Kept {
        scope: w.current_scope(),
        record,
        data,
        remote,
        status,
        run: Cell::new(None),
    });
    let k1 = k.clone();
    look::keyed(
        w,
        col,
        move |w| {
            let (text, refused) = w.get(status);
            let mut out: Vec<Row> = w.get(data).map(|d| rows(&d)).unwrap_or_default();
            if let Some(preview) = w.get(remote) {
                out.push(Row::Remote(preview));
            }
            if refused || (!text.is_empty() && !out.is_empty()) {
                out.insert(0, Row::Status { text, refused });
            }
            out
        },
        move |w, parent, row: &Row| build(w, &k1, parent, row),
    );
    ask(w, &k);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn revoking_access_clears_a_preview_and_removing_the_card_stops_its_feed() {
        use lince_content::bus::{Body, Envelope, Progress, Receipt, Reply, Request};
        let (mut c, _block) = lince_content::harness::headless_content(Default::default()).unwrap();
        let w = &mut c.w;
        let scope = w.new_scope_in(w.rt.root());
        let card = w.within(scope, |w| {
            Rc::new(Kept {
                scope,
                record: 7,
                data: w.signal(None),
                remote: w.signal(None),
                status: w.signal((Arc::from(""), false)),
                run: Cell::new(None),
            })
        });
        let start = |w: &mut World| {
            ask(w, &card);
            w.flush();
            let Some(Request::Run { id, .. }) = w.store.out.pop() else {
                panic!()
            };
            id
        };
        let id = start(w);
        let preview = RemotePreview {
            label: "Other Organ".into(),
            picture: Some(Arc::from([1u8])),
        };
        let progress = Progress {
            partial: Some(Reply::new(preview.clone())),
            ..Default::default()
        };
        w.apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Progress { id, progress },
        });
        w.flush();
        assert_eq!(w.get(card.remote), Some(preview));
        w.apply_envelope(&Envelope {
            stamp: 2,
            body: Body::Receipt(Receipt::Done {
                id,
                result: Err("forbidden: revoked".into()),
            }),
        });
        w.flush();
        assert_eq!(w.get(card.remote), None);
        assert_eq!(w.get(card.status), ("revoked".into(), true));
        let new_id = start(w);
        w.dispose(scope);
        assert!(matches!(w.store.out.pop(), Some(Request::Stop { id }) if id == new_id));
    }

    #[test]
    fn a_record_with_nothing_shows_nothing() {
        assert!(rows(&json!({ "record": "rec_1", "resource": null, "related": [], "quantities": [], "actions": [] })).is_empty(), "SV65");
        assert!(rows(&J::Null).is_empty());
    }

    #[test]
    fn the_card_lists_the_resource_the_related_and_the_declared_controls() {
        let data = json!({
            "record": "rec_1",
            "resource": { "uri": "https://example.org/papers/on-sand.pdf", "media_type": "application/pdf" },
            "related": [
                { "uri": "file:///trails/Lince.lingua", "predicate": "cites", "direction": "out" },
                { "uid": "rec_2", "title": "Glass", "quantity": "3", "predicate": "part of", "direction": "in" },
                { "uid": "rec_3", "predicate": "made from", "direction": "out" },
            ],
            "quantities": [{ "label": "Done", "index": 0 }, { "label": "Half", "index": 2 }, { "index": 3 }],
            "actions": [{ "label": "", "index": 1 }, { "label": "Mark reviewed", "index": 4 }],
        });
        let r = rows(&data);
        assert_eq!(r[0], Row::Refresh, "SV66");
        assert!(
            matches!(&r[1], Row::Resource { label, .. } if &**label == "on sand.pdf · application/pdf"),
            "{:?}",
            r[1]
        );
        assert_eq!(r[2], Row::Offline(REFERENCED.into()), "SV68");
        assert_eq!(
            r[3],
            Row::Keep {
                label: KEEP.into(),
                representation: None
            },
            "SV67"
        );
        assert_eq!(r[4], Row::LocalCopy);
        assert_eq!(
            r[5],
            Row::Address {
                label: "cites → Lince".into(),
                uri: "file:///trails/Lince.lingua".into()
            },
            "SV70"
        );
        assert_eq!(
            r[6],
            Row::Record {
                label: "part of ← Glass (3)".into(),
                uid: "rec_2".into()
            }
        );
        assert_eq!(
            r[7],
            Row::Record {
                label: "made from → rec_3 (0)".into(),
                uid: "rec_3".into()
            }
        );
        assert_eq!(
            r[8],
            Row::Quantity {
                label: "Done".into(),
                index: 0
            },
            "SV71"
        );
        assert_eq!(
            r[9],
            Row::Quantity {
                label: "Half".into(),
                index: 2
            }
        );
        assert_eq!(
            r[10],
            Row::Change {
                label: APPLY.into(),
                index: 1
            }
        );
        assert_eq!(
            r[11],
            Row::Change {
                label: "Mark reviewed".into(),
                index: 4
            }
        );
        assert_eq!(r.len(), 12, "a quantity without a label is not offered");
        let many: Vec<J> = (0..40)
            .map(|i| json!({ "label": "x", "index": i }))
            .collect();
        assert_eq!(
            rows(&json!({ "actions": many }))
                .iter()
                .filter(|r| matches!(r, Row::Change { .. }))
                .count(),
            MAX_ACTIONS
        );
    }

    #[test]
    fn a_video_offers_its_alternatives_and_its_interval() {
        let data = json!({
            "record": "rec_1",
            "local": false,
            "cached": { "bytes": 4096, "total_bytes": 9000 },
            "resource": { "uri": "https://example.org/talk.mp4", "media_type": "video/mp4", "title": "Talk", "locator": { "start_ms": 1500 }, "representations": [{ "label": "small", "uri": "https://example.org/talk-small.mp4" }] },
        });
        let r = rows(&data);
        assert_eq!(r[1], Row::Offline(PARTIAL.into()), "SV68");
        assert_eq!(
            r[3],
            Row::Keep {
                label: "Keep small offline".into(),
                representation: Some(0)
            },
            "SV67"
        );
        assert_eq!(
            r[5],
            Row::Interval {
                start: "1.5".into(),
                end: "".into(),
                representations: vec!["small".into()]
            },
            "SV69"
        );
        assert_eq!(
            rows(&json!({ "local": true, "resource": { "uri": "file:///a.png" } }))[1],
            Row::Offline(OFFLINE.into())
        );
        assert_eq!(interval_ms(" 2.5 "), Some(2_500));
        assert_eq!(interval_ms("-1"), None);
        assert_eq!(interval_ms("soon"), None);
    }
}
