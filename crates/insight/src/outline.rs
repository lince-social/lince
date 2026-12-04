//! The Source view's outline (SV20–SV36): the documents of a source as a tree, a folder's files,
//! and the Records of the documents being previewed, flattened into the lines a list shows.
//!
//! [`tree`] is the product's engine-free tree, as it is. What is open is a small state apart from
//! the data ([`State`]); [`lines`] gives the lines to show for it, so a toggle changes only the
//! rows under it and the list keeps its place (SV26, SV27).

use serde_json::Value as J;
use std::collections::BTreeSet;
use std::sync::Arc;

mod tree;

/// The longest body shown for one Record, in characters.
pub const MAX_BODY: usize = 4_000;
/// The deepest indentation (SV22).
pub const MAX_DEPTH: usize = 20;

/// An address without its fragment.
fn bare(value: &str) -> String {
    value
        .split_once('#')
        .map_or(value, |(address, _)| address)
        .to_string()
}

/// A document's name for a row or a link (SV22): its file name without ".lingua", with "-" and
/// "_" read as spaces.
pub fn link_label(uri: &str) -> String {
    let address = bare(uri);
    let path = address
        .split_once('?')
        .map_or(address.as_str(), |(path, _)| path)
        .trim_end_matches('/');
    let name = path
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty() && !name.ends_with(':'))
        .unwrap_or(uri);
    name.trim_end_matches(".lingua").replace(['-', '_'], " ")
}

/// What is open in an outline (SV23–SV26).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    expanded: BTreeSet<String>,
    closed: BTreeSet<String>,
    previewing: BTreeSet<String>,
    all: bool,
}

impl State {
    /// Every row is open ("Expand all" was pressed).
    pub fn all(&self) -> bool {
        self.all
    }

    fn open(&self, key: &str) -> bool {
        (self.all && !self.closed.contains(key)) || self.expanded.contains(key)
    }

    /// Opens or closes the row `key`; with every row open, a toggle closes only that row.
    pub fn toggle(&mut self, key: &str) {
        if self.open(key) {
            self.expanded.remove(key);
            if self.all {
                self.closed.insert(key.to_string());
            }
        } else {
            self.closed.remove(key);
            self.expanded.insert(key.to_string());
        }
    }

    /// Shows or hides the Records of document `key` under its row (SV24).
    pub fn preview(&mut self, key: &str) {
        if !self.previewing.remove(key) {
            self.previewing.insert(key.to_string());
        }
    }

    /// "Expand all" opens every row; "Collapse all" closes all and forgets single toggles.
    pub fn set_all(&mut self, all: bool) {
        self.all = all;
        self.closed.clear();
        if !all {
            self.expanded.clear();
        }
    }
}

/// What "👁" on a row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preview {
    /// A folder: nothing to preview (SV28).
    None,
    /// A document: its Records show under the row.
    Records,
    /// A file of a folder: it opens in a new Source view (SV29).
    File,
}

/// One line of the outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// A document, a folder or a file (SV21–SV24, SV28).
    Doc {
        key: Arc<str>,
        depth: u8,
        title: Arc<str>,
        children: bool,
        open: bool,
        preview: Preview,
        previewing: bool,
    },
    /// "The source or location changed. …" above a Record (SV31).
    Notice,
    /// "{title} · {state}" (SV30).
    Title(Arc<str>),
    /// A Record's body, as plain text (SV32).
    Body(Arc<str>),
    /// "#{predicate}" or "#{predicate} → {title}" (SV33).
    Tag(Arc<str>),
    /// An assertion with an address: "#{predicate} → {document name}", opening it in this view.
    Link { label: Arc<str>, uri: Arc<str> },
    /// A Record already in the Cell: "Open Record" (SV34).
    Record { uid: Arc<str> },
    /// A file among the Records: "Open file" (SV36).
    File { uri: Arc<str> },
    /// A Record's media reference (SV35, SV61): "{title} · {media type}" with the media block;
    /// `resource` is the backend's resource as JSON text.
    Resource { label: Arc<str>, resource: Arc<str> },
}

pub const REVIEW: &str =
    "The source or location changed. Review this reference before accepting the update.";

/// How many Records the answer lists.
pub fn records(data: &J) -> usize {
    data["records"].as_array().map_or(0, Vec::len)
}

/// Whether the answer is something to outline: a source's Records or a folder's files.
pub fn browsable(data: &J) -> bool {
    data["records"].is_array() || data["files"].is_array()
}

/// A Record's state as its title line names it (SV30).
fn state(record: &J) -> &'static str {
    match record["state"].as_str() {
        Some("create") => "New Record",
        Some("reuse") => "Already in Cell",
        Some("update_available") => "Updated source",
        Some("source") if record["saved"] == true => "Saved source snapshot",
        Some("source") if record["cached"] == true => "HTTP cache",
        Some("source") => "Source document",
        _ => "",
    }
}

fn record_lines(record: &J, titles: &std::collections::BTreeMap<&str, &str>, out: &mut Vec<Line>) {
    if record["state"] == "file" {
        if let Some(uri) = record["uid"].as_str() {
            out.push(Line::File { uri: uri.into() });
        }
        return;
    }
    if record["reference_review"] == true {
        out.push(Line::Notice);
    }
    let title = record["title"].as_str().unwrap_or("Record");
    out.push(Line::Title(
        format!(
            "{title} · {}{}",
            state(record),
            if record["personal"] == true {
                " · personal"
            } else {
                ""
            }
        )
        .into(),
    ));
    if let Some(body) = record["body"].as_str().filter(|b| !b.is_empty()) {
        let mut text: String = body.chars().take(MAX_BODY).collect();
        if text.len() < body.len() {
            text.push('…');
        }
        out.push(Line::Body(text.into()));
    }
    for assertion in record["assertions"].as_array().into_iter().flatten() {
        let predicate = assertion["predicate"].as_str().unwrap_or("assertion");
        if let Some(uri) = assertion["uri"].as_str() {
            out.push(Line::Link {
                label: format!("#{predicate} → {}", link_label(uri)).into(),
                uri: uri.into(),
            });
            continue;
        }
        let object = assertion["object"]
            .as_str()
            .and_then(|uid| titles.get(uid))
            .copied();
        out.push(Line::Tag(
            object
                .map_or_else(
                    || format!("#{predicate}"),
                    |object| format!("#{predicate} → {object}"),
                )
                .into(),
        ));
    }
    if matches!(record["state"].as_str(), Some("reuse" | "update_available"))
        && let Some(uid) = record["uid"].as_str()
    {
        out.push(Line::Record { uid: uid.into() });
    }
    let resource = &record["resource"];
    if let Some(uri) = resource["uri"].as_str().filter(|uri| !uri.is_empty()) {
        let name = resource["title"]
            .as_str()
            .filter(|t| !t.is_empty())
            .map_or_else(|| link_label(uri), str::to_owned);
        let label = match resource["media_type"].as_str().filter(|t| !t.is_empty()) {
            Some(media_type) => format!("{name} · {media_type}"),
            None => name,
        };
        out.push(Line::Resource {
            label: label.into(),
            resource: resource.to_string().into(),
        });
    }
}

/// The lines to show of answer `data` with `state` open: each document reached from the roots in
/// tree order — a document once, even when imports form a cycle (SV23) — and, with every row
/// open, the documents the entry does not reach as more top-level rows (SV26).
pub fn lines(data: &J, state: &State) -> Vec<Line> {
    let files = !data["records"].is_array();
    let tree = if files {
        tree::Tree::files(data)
    } else {
        tree::Tree::records(data)
    };
    let tree::Tree {
        nodes,
        roots,
        titles,
        content,
    } = tree;
    let mut pending: Vec<(String, usize)> = Vec::new();
    if state.all {
        let mut reachable = BTreeSet::new();
        let mut discover = roots.clone();
        while let Some(key) = discover.pop() {
            if reachable.insert(key.clone())
                && let Some(branch) = nodes.get(&key)
            {
                discover.extend(branch.children.iter().cloned());
            }
        }
        pending.extend(
            nodes
                .keys()
                .rev()
                .filter(|key| !reachable.contains(*key))
                .cloned()
                .map(|key| (key, 0)),
        );
    }
    pending.extend(roots.into_iter().rev().map(|key| (key, 0)));
    let mut visited = BTreeSet::new();
    let mut out = Vec::new();
    while let Some((key, depth)) = pending.pop() {
        if !visited.insert(key.clone()) {
            continue;
        }
        let Some(branch) = nodes.get(&key) else {
            continue;
        };
        let children: Vec<&String> = branch
            .children
            .iter()
            .filter(|child| nodes.contains_key(*child) && !visited.contains(*child))
            .collect();
        let open = state.open(&key);
        let has_children = !children.is_empty();
        if open {
            pending.extend(
                children
                    .into_iter()
                    .rev()
                    .map(|child| (child.clone(), depth + 1)),
            );
        }
        let preview = match (&content, branch.members.is_empty()) {
            (_, true) => Preview::None,
            (tree::Content::Records(_), false) => Preview::Records,
            (tree::Content::Files(_), false) => Preview::File,
        };
        let previewing = preview == Preview::Records && state.previewing.contains(&key);
        let address = match &content {
            tree::Content::Files(files) => branch
                .members
                .first()
                .and_then(|&index| files.get(index))
                .copied()
                .unwrap_or(key.as_str()),
            tree::Content::Records(_) => key.as_str(),
        };
        out.push(Line::Doc {
            key: address.into(),
            depth: depth.min(MAX_DEPTH) as u8,
            title: branch.title.as_str().into(),
            children: has_children,
            open,
            preview,
            previewing,
        });
        if previewing && let tree::Content::Records(records) = &content {
            for record in branch
                .members
                .iter()
                .filter_map(|&index| records.get(index))
            {
                record_lines(record, &titles, &mut out);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn source() -> J {
        json!({
            "entry": "file:///trails/root.lingua#intro",
            "records": [
                {"uid": "r1", "base": "file:///trails/root.lingua", "title": "Root", "state": "source", "saved": true, "body": "Hello", "assertions": [{"predicate": "about", "object": "r2"}, {"predicate": "see", "uri": "file:///trails/other-notes.lingua"}]},
                {"uid": "r2", "base": "file:///trails/child.lingua", "title": "Child", "state": "reuse", "personal": true},
            ],
            "documents": [
                {"uri": "file:///trails/root.lingua", "children": ["file:///trails/child.lingua", "file:///trails/root.lingua"]},
                {"uri": "file:///trails/child.lingua"},
                {"uri": "file:///trails/apart.lingua"},
            ],
        })
    }

    fn docs(lines: &[Line]) -> Vec<&str> {
        lines
            .iter()
            .filter_map(|l| {
                if let Line::Doc { title, .. } = l {
                    Some(&**title)
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn it_starts_collapsed_and_a_toggle_opens_only_its_row() {
        let data = source();
        let mut state = State::default();
        assert_eq!(docs(&lines(&data, &state)), ["Root"], "SV25");
        state.toggle("file:///trails/root.lingua");
        assert_eq!(
            docs(&lines(&data, &state)),
            ["Root", "Child"],
            "SV23: the cycle shows once"
        );
        state.set_all(true);
        assert_eq!(
            docs(&lines(&data, &state)),
            ["Root", "Child", "apart"],
            "SV26: what the entry does not reach follows"
        );
        state.toggle("file:///trails/root.lingua");
        assert_eq!(
            docs(&lines(&data, &state)),
            ["Root", "apart"],
            "SV26: a toggle closes only that row (Child is under it)"
        );
        state.set_all(false);
        assert_eq!(docs(&lines(&data, &state)), ["Root"]);
    }

    #[test]
    fn a_preview_lists_the_documents_records() {
        let data = source();
        let mut state = State::default();
        state.preview("file:///trails/root.lingua");
        let l = lines(&data, &state);
        assert_eq!(
            l[1],
            Line::Title("Root · Saved source snapshot".into()),
            "SV30"
        );
        assert_eq!(l[2], Line::Body("Hello".into()));
        assert_eq!(l[3], Line::Tag("#about → Child".into()), "SV33");
        assert_eq!(
            l[4],
            Line::Link {
                label: "#see → other notes".into(),
                uri: "file:///trails/other-notes.lingua".into()
            }
        );
        state.toggle("file:///trails/root.lingua");
        state.preview("file:///trails/child.lingua");
        let l = lines(&data, &state);
        assert!(l.contains(&Line::Title("Child · Already in Cell · personal".into())));
        assert!(l.contains(&Line::Record { uid: "r2".into() }), "SV34");
    }

    #[test]
    fn a_records_media_reference_is_its_last_line() {
        let data = json!({
            "records": [{"uid": "r1", "base": "file:///t/a.lingua", "title": "A", "state": "source", "resource": {"uri": "https://example.invalid/talk.mp4", "media_type": "video/mp4", "title": "Talk"}}],
            "documents": [{"uri": "file:///t/a.lingua"}],
        });
        let mut state = State::default();
        state.preview("file:///t/a.lingua");
        let l = lines(&data, &state);
        assert!(
            matches!(l.last(), Some(Line::Resource { label, resource }) if &**label == "Talk · video/mp4" && resource.contains("talk.mp4")),
            "SV35"
        );
    }

    #[test]
    fn a_folder_lists_its_files_without_previews_for_folders() {
        let data = json!({"entry": "file:///trails", "files": ["file:///trails/a.lingua", "file:///trails/deep/b_c.lingua"]});
        let mut state = State::default();
        state.set_all(true);
        let l = lines(&data, &state);
        assert!(l.iter().any(|l| matches!(l, Line::Doc { title, preview: Preview::File, .. } if &**title == "b c")), "SV28, SV29");
        assert!(matches!(
            &l[0],
            Line::Doc {
                preview: Preview::None,
                children: true,
                ..
            }
        ));
        assert_eq!(
            link_label("https://example.invalid/first-document.lingua#part"),
            "first document"
        );
    }
}
