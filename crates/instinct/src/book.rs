//! The book a reader shows (I8–I10 changed): the handbook's entries as the Program read them on
//! its worker, plain data. The reader does no file I/O.

use std::sync::Arc;

/// One entry of the book: a page of the handbook, or a "Reference" Record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// The entry's name: its slug, else its uid (I10).
    pub id: Arc<str>,
    pub uid: Arc<str>,
    pub title: Arc<str>,
    /// The chapter's title, or "Reference".
    pub chapter: Arc<str>,
    /// The page's text, without surrounding `"""`.
    pub body: Arc<str>,
    /// A lesson starts from this page: "Free" and "Assisted" are offered, and its learning
    /// progress shown (I15).
    pub lesson: bool,
    /// The earlier pages this one builds on, by name (I17).
    pub foundations: Vec<Arc<str>>,
    /// The page's reference page, by name (I17).
    pub reference: Option<Arc<str>>,
    /// The daily habit helper follows the text (I19: the "Karma" page).
    pub habit: bool,
}

/// The book, or why there is none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Book {
    /// False until the Program has read the handbook.
    pub loaded: bool,
    /// The entries in order: the handbook's pages, then "Reference" (I10).
    pub pages: Vec<Page>,
    /// Why the handbook could not be loaded (I6).
    pub error: Option<Arc<str>>,
}

/// A reference as a link writes it, without "@" or "record:" (I18).
pub fn bare(reference: &str) -> &str {
    let r = reference.trim();
    r.strip_prefix("record:")
        .or_else(|| r.strip_prefix('@'))
        .unwrap_or(r)
        .trim()
}

impl Book {
    /// The entry a reference names: by its name or its uid, with or without "@" or "record:".
    pub fn find(&self, reference: &str) -> Option<usize> {
        let r = bare(reference);
        if r.is_empty() {
            return None;
        }
        self.pages.iter().position(|p| &*p.id == r || &*p.uid == r)
    }

    /// The entry to open for a saved or chosen name: itself, else the first (I26).
    pub fn open(&self, page: Option<&str>) -> usize {
        page.and_then(|p| self.pages.iter().position(|e| &*e.id == p))
            .unwrap_or(0)
    }

    /// Whether entry `i` is kept by the filter `query` (I13): "{name} {title} {chapter}" contains
    /// it, trimmed, case ignored; an empty text keeps all.
    pub fn matches(&self, i: usize, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        let Some(p) = self.pages.get(i) else {
            return false;
        };
        q.is_empty()
            || format!("{} {} {}", p.id, p.title, p.chapter)
                .to_lowercase()
                .contains(&q)
    }
}

/// Whether a saved entry name may be kept (I26): 1–256 bytes without control characters.
pub fn valid_page(page: &str) -> bool {
    !page.is_empty() && page.len() <= 256 && !page.chars().any(char::is_control)
}

/// The links of a page's text, in order, each once: its words and where it leads (I18). Inline
/// links `[words](destination)` outside code; pictures are not links.
pub fn links(body: &str) -> Vec<(Arc<str>, Arc<str>)> {
    let mut out: Vec<(Arc<str>, Arc<str>)> = Vec::new();
    let mut fenced = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut rest = line;
        while let Some(open) = rest.find('[') {
            let picture = open > 0 && rest.as_bytes()[open - 1] == b'!';
            let after = &rest[open + 1..];
            let Some(close) = after.find("](") else { break };
            let words = &after[..close];
            let tail = &after[close + 2..];
            let Some(end) = tail.find(')') else { break };
            let destination = tail[..end].split_whitespace().next().unwrap_or("");
            if !picture
                && !words.contains('[')
                && !destination.is_empty()
                && !out.iter().any(|(_, d)| &**d == destination)
            {
                out.push((Arc::from(words.trim()), Arc::from(destination)));
            }
            rest = &tail[end + 1..];
        }
    }
    out
}

/// Where a link leads (I18).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// An entry of the book: opened in the reader.
    Entry(usize),
    /// Another Record, by slug or uid: its full view.
    Record(Arc<str>),
    /// An address, a ".lingua#" reference or a "#" reference: the source view.
    Source(Arc<str>),
}

/// Where `destination` leads in `book`.
pub fn target(book: &Book, destination: &str) -> Target {
    if let Some(i) = book.find(destination) {
        return Target::Entry(i);
    }
    let d = destination.trim();
    if d.contains("://") || d.contains(".lingua#") || d.starts_with('#') {
        return Target::Source(Arc::from(d));
    }
    Target::Record(Arc::from(bare(d)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> Book {
        let page = |id: &str, uid: &str, title: &str, chapter: &str| Page {
            id: id.into(),
            uid: uid.into(),
            title: title.into(),
            chapter: chapter.into(),
            ..Default::default()
        };
        Book {
            loaded: true,
            pages: vec![
                page(
                    "learn-philosophy",
                    "r_1",
                    "Welcome",
                    "Welcome and finding help",
                ),
                page("karma", "r_2", "Karma", "Reference"),
            ],
            error: None,
        }
    }

    #[test]
    fn an_entry_is_found_by_name_or_uid_with_or_without_a_prefix() {
        let b = book();
        assert_eq!(b.find("@karma"), Some(1));
        assert_eq!(b.find("record:r_1"), Some(0));
        assert_eq!(b.find("r_2"), Some(1));
        assert_eq!(b.find("nothing"), None);
        assert_eq!(b.find(""), None);
        assert_eq!(
            b.open(Some("gone")),
            0,
            "I26: a saved entry no longer in the book opens the first"
        );
        assert_eq!(b.open(Some("karma")), 1);
    }

    #[test]
    fn the_filter_reads_name_title_and_chapter_case_ignored() {
        let b = book();
        assert!(b.matches(0, "  WELCOME "));
        assert!(b.matches(1, "reference"));
        assert!(!b.matches(0, "karma"));
        assert!(b.matches(0, ""), "an empty text keeps all");
        assert!(
            !b.matches(0, "wel\ncome"),
            "I14: a text with a line break matches nothing"
        );
    }

    #[test]
    fn links_are_read_outside_code_and_pictures_are_not_links() {
        let body = "See [Karma](@karma) and [the site](https://lince.social \"t\").\n![a picture](x.png)\n```\n[not](this)\n```\nAgain [Karma](@karma).";
        let l = links(body);
        assert_eq!(
            l,
            vec![
                (Arc::from("Karma"), Arc::from("@karma")),
                (Arc::from("the site"), Arc::from("https://lince.social"))
            ]
        );
        let b = book();
        assert_eq!(target(&b, "@karma"), Target::Entry(1));
        assert_eq!(
            target(&b, "https://lince.social"),
            Target::Source("https://lince.social".into())
        );
        assert_eq!(
            target(&b, "Lince.lingua#x"),
            Target::Source("Lince.lingua#x".into())
        );
        assert_eq!(target(&b, "record:r_9"), Target::Record("r_9".into()));
    }

    #[test]
    fn a_saved_entry_name_is_bounded() {
        assert!(valid_page("karma"));
        assert!(!valid_page("") && !valid_page(&"x".repeat(257)) && !valid_page("a\nb"));
    }
}
