//! What each element holds (the Laboratory's "Sand resources"): a table of the elements with what Content keeps for each and how
//! the Stage holds its placement, sorted, eight to a page, each with its start-up issues.
//!
//! **What is counted.** Per element, on the Content thread ([`capture`]): its live rows, the
//! bytes of the text they show, its fields, its rows that take input, its lists, the queries it
//! owns with the Records they hold, and the cards it places. From the Stage thread
//! ([`crate::adding::Adder::standing`], merged by [`stand`]): the Stage workspace of its
//! placement, whether it is hidden, what moves it and whether it moved within the last second.
//! Time and memory per element are not measured: the memory audit (`memory::audit`, the
//! `resources` step) has the process's totals.
//!
//! **Start-up issues.** An element that did not come up says why: nothing builds it (a kind this
//! program does not know), it is shown and not built yet, a query of its own ended with a reason
//! (failed) or still loads its first result (waiting). A text that did not save is named with the
//! store's count, not per element: a Record's save state belongs to the Record.

use std::collections::HashMap;

use lince_content::world::World;
use serde_json::json;

use crate::adding::Standing;

/// How many elements a page lists.
pub const PAGE: usize = 8;

/// Why an element did not come up, or what it waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub failed: bool,
    pub reason: String,
}

/// One element's counts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    pub item: u32,
    pub name: String,
    /// Its rows exist (it is shown at full detail, or was within the last seconds).
    pub built: bool,
    pub rows: usize,
    pub text_bytes: usize,
    pub fields: usize,
    pub controls: usize,
    pub lists: usize,
    pub queries: usize,
    pub records: usize,
    pub cards: usize,
    /// How the Stage holds its placement; `None` until the Stage answered, or when it has none.
    pub standing: Option<Standing>,
    pub issues: Vec<Issue>,
}

/// The table and the totals above it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub elements: Vec<Element>,
    pub built: usize,
    pub rows: usize,
    pub queries: usize,
    /// Texts whose last save was refused (the store's count).
    pub save_errors: usize,
}

/// What the table is sorted by, largest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Rows,
    Text,
    Records,
    Moving,
}

impl Sort {
    pub fn next(self) -> Sort {
        match self {
            Sort::Rows => Sort::Text,
            Sort::Text => Sort::Records,
            Sort::Records => Sort::Moving,
            Sort::Moving => Sort::Rows,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Sort::Rows => "rows",
            Sort::Text => "text bytes",
            Sort::Records => "Records held",
            Sort::Moving => "moving now",
        }
    }

    fn value(self, e: &Element) -> usize {
        match self {
            Sort::Rows => e.rows,
            Sort::Text => e.text_bytes,
            Sort::Records => e.records,
            Sort::Moving => usize::from(e.standing.is_some_and(|s| s.moving)),
        }
    }
}

/// What Content holds for each element that is not a backdrop, read on the Content thread. The
/// Stage's part of each row is empty until [`stand`].
pub fn capture(w: &World) -> Snapshot {
    let mut elements: HashMap<u32, Element> = HashMap::new();
    for it in w.items.values().filter(|it| !it.presentational) {
        let mut e = Element {
            item: it.id,
            name: if it.title.trim().is_empty() {
                "Untitled".to_string()
            } else {
                it.title.to_string()
            },
            built: it.is_live(),
            ..Element::default()
        };
        if it.builder.is_none() && it.owner.is_none() {
            e.issues.push(Issue {
                failed: true,
                reason: "Nothing builds this element: its kind is not known to this program".into(),
            });
        } else if it.demand == lince_wire::Lod::Live && !it.is_live() {
            e.issues.push(Issue {
                failed: false,
                reason: "Shown, and not built yet".into(),
            });
        }
        elements.insert(it.id, e);
    }
    let owners: Vec<u32> = w
        .items
        .values()
        .filter(|it| !it.presentational)
        .filter_map(|it| it.owner)
        .collect();
    for owner in owners {
        if let Some(e) = elements.get_mut(&owner) {
            e.cards += 1;
        }
    }
    let mut rows = 0;
    for n in 0..w.rows.item.len() as u32 {
        if !w.rows.is_live(n) {
            continue;
        }
        let Some(e) = elements.get_mut(&w.rows.item[n as usize]) else {
            continue;
        };
        rows += 1;
        e.rows += 1;
        if let Some(text) = w.rows.text.get(&n) {
            e.text_bytes += text.text.len();
        }
        e.fields += usize::from(w.fields.contains_key(&n));
        e.controls += usize::from(w.rows.handlers.contains_key(&n));
        e.lists += usize::from(w.lists.contains_key(&n));
    }
    let mut queries = 0;
    for sub in w.store.subs.values() {
        let Some(owner) = sub.owner else { continue };
        let Some(e) = elements.get_mut(&owner) else {
            continue;
        };
        queries += 1;
        e.queries += 1;
        e.records += sub.keys.len();
        match &sub.closed {
            Some(reason) => e.issues.push(Issue {
                failed: true,
                reason: format!("A query of its own ended: {reason}"),
            }),
            None if sub.catching_up => e.issues.push(Issue {
                failed: false,
                reason: "Loading its Records".into(),
            }),
            None => {}
        }
    }
    let mut elements: Vec<Element> = elements.into_values().collect();
    elements.sort_by_key(|e| e.item);
    let built = elements.iter().filter(|e| e.built).count();
    Snapshot {
        elements,
        built,
        rows,
        queries,
        save_errors: w.store.errors.len(),
    }
}

/// The table with the Stage's answers: one per item of `items`, in order.
pub fn stand(snapshot: &Snapshot, items: &[u32], answers: &[Option<Standing>]) -> Snapshot {
    let mut next = snapshot.clone();
    for (item, answer) in items.iter().zip(answers) {
        if let Some(e) = next.elements.iter_mut().find(|e| e.item == *item) {
            e.standing = *answer;
        }
    }
    next
}

/// The elements in the table's order: a failed start first, then the sort's value, largest first,
/// then the item.
fn ordered(snapshot: &Snapshot, sort: Sort) -> Vec<&Element> {
    let mut rows: Vec<&Element> = snapshot.elements.iter().collect();
    let failed = |e: &Element| e.issues.iter().any(|i| i.failed);
    rows.sort_by(|a, b| {
        failed(b)
            .cmp(&failed(a))
            .then_with(|| sort.value(b).cmp(&sort.value(a)))
            .then_with(|| a.item.cmp(&b.item))
    });
    rows
}

/// How many pages the table has.
pub fn pages(snapshot: &Snapshot) -> usize {
    snapshot.elements.len().div_ceil(PAGE).max(1)
}

/// The page's lines: the totals, then each element's name, counts, standing and start-up issues.
pub fn lines(snapshot: &Snapshot, sort: Sort, page: usize) -> Vec<String> {
    let pages = pages(snapshot);
    let page = page % pages;
    let mut lines = vec![
        format!("Elements · {} · sorted by {} · page {} / {}", snapshot.elements.len(), sort.label(), page + 1, pages),
        "Counts of what Content keeps for each element and how the Stage holds it; time and memory per element are not measured.".to_string(),
        format!("Content: {} built · {} rows · {} queries · {} texts not saved", snapshot.built, snapshot.rows, snapshot.queries, snapshot.save_errors),
    ];
    for e in ordered(snapshot, sort)
        .into_iter()
        .skip(page * PAGE)
        .take(PAGE)
    {
        let standing = match e.standing {
            Some(s) => format!(
                "workspace {}{} · moved by {}{}",
                u32::from(s.workspace) + 1,
                if s.hidden { " · hidden" } else { "" },
                s.moved_by,
                if s.moving { " · moving" } else { "" }
            ),
            None => "no placement of its own".to_string(),
        };
        lines.push(format!(
            "{} [{}] · {}{}",
            e.name,
            e.item,
            standing,
            if e.built { "" } else { " · not built" }
        ));
        lines.push(format!("{} rows · {} text bytes · {} fields · {} controls · {} lists · {} queries / {} Records held · {} cards", e.rows, e.text_bytes, e.fields, e.controls, e.lists, e.queries, e.records, e.cards));
        if e.issues.is_empty() {
            lines.push("No start-up issue recorded".to_string());
        }
        for issue in &e.issues {
            lines.push(format!(
                "{}: {}",
                if issue.failed { "Failed" } else { "Waiting" },
                issue.reason
            ));
        }
    }
    lines
}

/// The table as the exported results carry it.
pub fn exported(snapshot: &Snapshot) -> serde_json::Value {
    let elements: Vec<serde_json::Value> = snapshot
        .elements
        .iter()
        .map(|e| {
            json!({
                "item": e.item,
                "name": e.name,
                "built": e.built,
                "rows": e.rows,
                "text_bytes": e.text_bytes,
                "fields": e.fields,
                "controls": e.controls,
                "lists": e.lists,
                "queries": e.queries,
                "records": e.records,
                "cards": e.cards,
                "standing": e.standing.map(|s| json!({ "workspace": s.workspace, "hidden": s.hidden, "moved_by": s.moved_by, "moving": s.moving })),
                "startup": e.issues.iter().map(|i| json!({ "failed": i.failed, "reason": i.reason })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({ "elements": elements, "built": snapshot.built, "rows": snapshot.rows, "queries": snapshot.queries, "texts_not_saved": snapshot.save_errors })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(item: u32, rows: usize, text_bytes: usize) -> Element {
        Element {
            item,
            name: format!("Sand {item}"),
            built: true,
            rows,
            text_bytes,
            ..Element::default()
        }
    }

    #[test]
    fn a_failed_start_comes_first_then_the_largest() {
        let mut broken = element(3, 1, 0);
        broken.issues.push(Issue {
            failed: true,
            reason: "A query of its own ended: no such source".into(),
        });
        let snapshot = Snapshot {
            elements: vec![element(1, 10, 500), element(2, 40, 20), broken],
            built: 3,
            rows: 51,
            queries: 0,
            save_errors: 0,
        };
        let by_rows: Vec<u32> = ordered(&snapshot, Sort::Rows)
            .iter()
            .map(|e| e.item)
            .collect();
        assert_eq!(by_rows, [3, 2, 1]);
        let by_text: Vec<u32> = ordered(&snapshot, Sort::Text)
            .iter()
            .map(|e| e.item)
            .collect();
        assert_eq!(by_text, [3, 1, 2]);
        let text = lines(&snapshot, Sort::Rows, 0);
        assert_eq!(text[0], "Elements · 3 · sorted by rows · page 1 / 1");
        assert_eq!(text[3], "Sand 3 [3] · no placement of its own");
        assert_eq!(text[5], "Failed: A query of its own ended: no such source");
        assert!(text.contains(&"No start-up issue recorded".to_string()));
    }

    #[test]
    fn the_table_is_paged_by_eight_and_takes_the_stages_answers() {
        let snapshot = Snapshot {
            elements: (1..=19).map(|i| element(i, i as usize, 0)).collect(),
            ..Snapshot::default()
        };
        assert_eq!(pages(&snapshot), 3);
        assert_eq!(
            lines(&snapshot, Sort::Rows, 2)[0],
            "Elements · 19 · sorted by rows · page 3 / 3"
        );
        assert_eq!(
            lines(&snapshot, Sort::Rows, 3)[0],
            "Elements · 19 · sorted by rows · page 1 / 3"
        );
        assert_eq!(pages(&Snapshot::default()), 1);
        let standing = Standing {
            workspace: 1,
            hidden: true,
            moved_by: "physics",
            moving: true,
        };
        let stood = stand(&snapshot, &[19, 7], &[Some(standing), None]);
        assert_eq!(
            lines(&stood, Sort::Moving, 0)[3],
            "Sand 19 [19] · workspace 2 · hidden · moved by physics · moving"
        );
        assert_eq!(
            exported(&stood)["elements"][18]["standing"]["moved_by"],
            "physics"
        );
        assert_eq!(Sort::Rows.next().next().next().next(), Sort::Rows);
    }
}
