use super::*;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Update(RecordId),
    Comment {
        root: RecordId,
        start: usize,
        end: usize,
    },
    Tools(Vec<RecordId>),
    Workspace {
        ids: Rc<[RecordId]>,
        retries: usize,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Turn {
    pub first: RecordId,
    pub reply: Option<RecordId>,
    pub active: bool,
    pub interrupted: bool,
    pub count: usize,
    pub root_window: u32,
    pub(super) phases: Vec<Phase>,
}

struct Member {
    row: Row,
    info: Value,
    state: Arc<str>,
}

fn pack(mut items: Vec<Member>) -> Row {
    let first = items[0].row.first().unwrap();
    let count = items.iter().map(|m| m.row.messages()).sum();
    let native = items[0].info["native"] == true;
    let root_window = items[0].info["root_window"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or_default();
    let reply = items.iter().rev().find(|m| m.info["reply"] == true);
    let waiting_for_agent = items[0].info["agent_open"] == true
        && items.last().is_some_and(|m| m.info["reply"] != true);
    let active = waiting_for_agent
        || items.iter().any(|m| {
            m.state.as_ref() == "writing"
                || matches!(m.info["status"].as_str(), Some("in_progress" | "working"))
        });
    let interrupted = reply.is_some_and(|m| m.state.as_ref() == "interrupted");
    let answer = reply
        .filter(|_| !waiting_for_agent || interrupted)
        .and_then(|m| m.row.first());
    let comments = items[0].info.get_mut("comments").map(Value::take);
    if items[0].info["reply"] == true && !native {
        let initial = items[1..]
            .iter()
            .take_while(|m| m.info["before_reply"] == true)
            .count();
        items[..=initial].rotate_left(1);
    }
    let mut phases = Vec::new();
    let mut start = 0;
    for m in items {
        let end = m.info["before"].as_u64().unwrap_or_default() as usize;
        if native && end > start {
            phases.push(Phase::Comment {
                root: first,
                start,
                end,
            });
            start = end;
        }
        match m.row {
            Row::Message(r) if Some(r) == answer => {}
            Row::Message(r) if m.info["reply"] == true => phases.push(Phase::Update(r)),
            Row::Message(r) => match phases.last_mut() {
                Some(Phase::Tools(ids)) => ids.push(r),
                _ => phases.push(Phase::Tools(vec![r])),
            },
            Row::Steps { ids, retries } => phases.push(Phase::Workspace { ids, retries }),
            _ => unreachable!(),
        }
    }
    if let Some(Value::Array(cuts)) = comments {
        for end in cuts.iter().filter_map(Value::as_u64).map(|n| n as usize) {
            if end > start {
                phases.push(Phase::Comment {
                    root: first,
                    start,
                    end,
                });
                start = end;
            }
        }
    }
    if phases.is_empty() && root_window == 0 {
        return Row::Message(first);
    }
    Row::Turn(Rc::new(Turn {
        first,
        reply: answer,
        active,
        interrupted,
        count,
        root_window,
        phases,
    }))
}

pub(super) fn group(w: &mut World, st: &St, rows: Vec<Row>) -> Vec<Row> {
    let mut ordered = Vec::new();
    let mut groups = FxHashMap::<String, Vec<Member>>::default();
    for row in rows.into_iter().rev() {
        let Some(id) = row.first() else { continue };
        let tag = st.text(w, id, st.f.tool);
        if tag.is_empty() {
            ordered.push(Ok(row));
            continue;
        }
        let info: Value = serde_json::from_str(&tag).unwrap_or_default();
        if let Some(turn) = info["turn"].as_str() {
            let items = groups.entry(turn.to_owned()).or_default();
            if items.is_empty() {
                ordered.push(Err(turn.to_owned()));
            }
            items.push(Member {
                row,
                info,
                state: st.text(w, id, st.f.state),
            });
        } else {
            ordered.push(Ok(row));
        }
    }
    ordered
        .into_iter()
        .rev()
        .map(|entry| {
            entry.unwrap_or_else(|key| {
                let mut items = groups.remove(&key).unwrap();
                items.reverse();
                pack(items)
            })
        })
        .collect()
}

pub(super) fn visible_body(w: &mut World, st: &St, id: RecordId) -> Arc<str> {
    let saved = st.text(w, id, st.f.body);
    let text = if &*st.text(w, id, st.f.state) == "writing"
        && let Some(live) = w.get(st.agent).and_then(|a| a.preview(w, id))
        && live.starts_with(saved.as_ref())
    {
        live
    } else {
        saved
    };
    if st.single
        && let Ok(info) = serde_json::from_str::<Value>(&st.text(w, id, st.f.tool))
    {
        if let Some(offset) = info["comments"]
            .as_array()
            .and_then(|cuts| cuts.last())
            .and_then(Value::as_u64)
            && let Some(rest) = text
                .get(offset as usize..)
                .and_then(|s| s.strip_prefix('\n'))
        {
            return Arc::from(rest);
        }
        if let Some(offset) = info["offset"].as_u64()
            && let Some(rest) = text.get(offset as usize..)
            && (rest.is_empty() || rest.starts_with("\n\n"))
        {
            return Arc::from(rest.strip_prefix("\n\n").unwrap_or(rest));
        }
    }
    text
}
