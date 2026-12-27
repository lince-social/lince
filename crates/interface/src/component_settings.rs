use std::sync::Arc;

use lince_components::Kind;
use lince_components::kanban::KanbanDef;
use lince_components::todo::TodoDef;
use lince_content::bus::SubId;
use lince_scene::{Text, Value};

use crate::saving::Settings;
use nucleus::canvas::declaration::fields::TASK_QUERY_BYTES;

const _: () = assert!(TASK_QUERY_BYTES == lince_components::todo::MAX_PROTEIN_BYTES);
const _: () = assert!(TASK_QUERY_BYTES == lince_components::kanban::MAX_QUERY_BYTES);

pub mod key {
    pub const TODO_PROTEIN: &str = "todo.protein";
    pub const TODO_SHOW_IDS: &str = "todo.show-ids";
    pub const TODO_NEW_TASK: &str = "todo.new-task";
    pub const KANBAN_QUERY: &str = "kanban.query";
}

fn text<'a>(settings: &'a [(Text, Value)], k: &str) -> Option<&'a str> {
    settings.iter().find(|(s, _)| &**s == k).and_then(|(_, v)| {
        if let Value::Text(t) = v {
            Some(&**t)
        } else {
            None
        }
    })
}

pub fn kanban_query() -> Arc<str> {
    use protein::{Include, Order, Predicate, Protein, Source};
    let p = Protein {
        source: Source::Record,
        filter: vec![
            Predicate::KindEq("plain".into()),
            Predicate::ConceptIn("task".into()),
        ],
        fields: None,
        include: Include::default(),
        aggregate: None,
        order: vec![Order::Asc("due_date".into())],
        limit: None,
    };
    Arc::from(serde_json::to_string(&p).unwrap_or_default())
}

pub fn todo_def(settings: &[(Text, Value)], sub: SubId) -> TodoDef {
    let bounded = |t: &str, max: usize| -> Arc<str> {
        let mut end = t.len().min(max);
        while !t.is_char_boundary(end) {
            end -= 1;
        }
        Arc::from(&t[..end])
    };
    TodoDef {
        sub,
        protein: text(settings, key::TODO_PROTEIN)
            .filter(|s| s.len() <= TASK_QUERY_BYTES)
            .map(Arc::from)
            .unwrap_or_else(|| Arc::from("")),
        show_ids: settings
            .iter()
            .any(|(k, v)| &**k == key::TODO_SHOW_IDS && *v == Value::Bool(true)),
        new_task: bounded(text(settings, key::TODO_NEW_TASK).unwrap_or(""), 64 * 1024),
    }
}

pub fn kanban_def(settings: &[(Text, Value)], sub: SubId) -> KanbanDef {
    let query = text(settings, key::KANBAN_QUERY)
        .filter(|q| !q.is_empty() && q.len() <= TASK_QUERY_BYTES)
        .map_or_else(kanban_query, Arc::from);
    KanbanDef { sub, query }
}

pub fn settings_of(kind: &Kind, editor_source: &str) -> Settings {
    match kind {
        Kind::Todo(d) => {
            let mut s = vec![(
                Text::from(key::TODO_PROTEIN),
                Value::Text(Text::from(&*d.protein)),
            )];
            if d.show_ids {
                s.push((Text::from(key::TODO_SHOW_IDS), Value::Bool(true)));
            }
            if !d.new_task.is_empty() {
                s.push((
                    Text::from(key::TODO_NEW_TASK),
                    Value::Text(Text::from(&*d.new_task)),
                ));
            }
            s
        }
        Kind::Kanban(d) => vec![(
            Text::from(key::KANBAN_QUERY),
            Value::Text(Text::from(&*d.query)),
        )],
        Kind::Editor(d) => vec![(Text::from(editor_source), Value::Text(Text::from(&*d.doc)))],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_todos_and_a_kanbans_settings_round_trip_and_new_ones_read_as_defaults() {
        let d = TodoDef {
            sub: 4,
            protein: "groceries".into(),
            show_ids: true,
            new_task: "Call Ana".into(),
        };
        assert_eq!(
            todo_def(&settings_of(&Kind::Todo(d.clone()), "editor.source"), 4),
            d
        );
        let new = todo_def(&[], 5);
        assert_eq!(
            (&*new.protein, new.show_ids, &*new.new_task),
            ("", false, ""),
            "the focus queue"
        );
        assert_eq!(
            settings_of(&Kind::Todo(new), "editor.source"),
            [(Text::from(key::TODO_PROTEIN), Value::Text(Text::from("")))]
        );
        let k = KanbanDef {
            sub: 6,
            query: "{\"source\":\"record\"}".into(),
        };
        assert_eq!(
            kanban_def(&settings_of(&Kind::Kanban(k.clone()), "editor.source"), 6),
            k
        );
        assert_eq!(
            kanban_def(&[], 7).query,
            kanban_query(),
            "a new board's query"
        );
        let long = vec![(
            Text::from(key::KANBAN_QUERY),
            Value::Text(Text::from(&*"x".repeat(2_000))),
        )];
        assert_eq!(
            kanban_def(&long, 7).query,
            kanban_query(),
            "a query past the component's bound reads as a new board's"
        );
    }

    #[test]
    fn a_new_kanbans_query_is_one_the_adapter_reads() {
        let p: protein::Protein = serde_json::from_str(&kanban_query()).expect("the query reads");
        assert_eq!(p.source, protein::Source::Record);
        assert_eq!(p.filter.len(), 2);
    }
}
