//! Markdown blocks (`05b` §6, `02c` §7.2 "Long documents", C-17, C-88).
//!
//! A Record body is cut into blocks with stable ids: paragraphs, headings, code, list items (task
//! items with their state and where it is written), rules, table rows, pictures. Each block
//! carries its visible text and its inline spans (strong, emphasis, code, links, struck text) as
//! byte ranges of that text, and where it stands in the source. A block's id is the hash of its
//! kind and text and how many equal blocks came before it, so an edit gives a new id only to the
//! blocks it changed: their rows are made again, every other row stays.
//!
//! Blocks map to ordinary content (`World::markdown`): text with colour spans, monospace lines
//! for code, a row of cells for a table row, a checkbox for a task item, a picture by demand. A
//! short body is a column of block rows in its card; a long one is a measured virtual list of
//! blocks, so only blocks near the viewport exist.

use crate::rows::{NodeIdx, NodeKind, Role, Semantics};
use crate::style::{Dir, LayoutStyle, Sizing, TextStyle, Visual};
use crate::world::World;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};
use rustc_hash::{FxHashMap, FxHasher};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

/// Inline styles inside a block's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Inline {
    Strong,
    Emphasis,
    Code,
    Link,
    Strike,
}

/// What a block is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum BlockKind {
    Paragraph,
    /// A heading of level 1–6.
    Heading(u8),
    /// A code block, with its info string's first word.
    Code {
        lang: Option<Arc<str>>,
    },
    /// The first paragraph of a list item: its number when the list is ordered, and for a task
    /// item its state (where the source holds it is [`Block::task_at`]).
    Item {
        number: Option<u64>,
        task: Option<bool>,
    },
    /// A thematic break.
    Rule,
    /// A row of a table: its cells as byte ranges of the block's text (`head` for the header).
    TableRow {
        head: bool,
        cells: Arc<[Range<u32>]>,
    },
    /// A paragraph that is only a picture: its source and its alternative text (the block's).
    Image {
        source: Arc<str>,
    },
    /// A paragraph that is only a transclusion, `![[target]]` (the block's text is the target):
    /// built by the host ([`BlockHook`]); without one it shows as its source.
    Embed {
        target: Arc<str>,
    },
    /// Raw HTML, shown as text.
    Html,
}

/// One block of a body.
#[derive(Clone, Debug)]
pub struct Block {
    pub id: u64,
    pub kind: BlockKind,
    /// List nesting (0 outside lists) and quote nesting.
    pub indent: u8,
    pub quote: u8,
    pub text: Arc<str>,
    /// Inline styles, as byte ranges of `text`.
    pub spans: Arc<[(Range<u32>, Inline)]>,
    /// The links in the text: the bytes of `text` each one shows, and its target — a Markdown
    /// link's destination, an autolink's address, a wiki link's target (`[[target]]`,
    /// `[[Title|target]]`: the Title is the text shown), a mention's slug (`@slug`).
    pub links: Arc<[(Range<u32>, Arc<str>)]>,
    /// The block's bytes in the source, and for a task item the byte that holds its state (`x`
    /// or a space). Where a block stands is not what it shows: equality leaves them out, so an
    /// edit above a block does not make its row again.
    pub source: Range<u32>,
    pub task_at: Option<u32>,
}

impl PartialEq for Block {
    fn eq(&self, o: &Block) -> bool {
        self.id == o.id
            && self.kind == o.kind
            && self.indent == o.indent
            && self.quote == o.quote
            && self.text == o.text
            && self.spans == o.spans
            && self.links == o.links
    }
}

/// Bodies at most this long are parsed on the Content thread (a few µs); longer ones on a worker.
pub const INLINE_PARSE_BYTES: usize = 4096;

/// The most blocks a body gives; the rest of a longer body is one last paragraph of its text.
pub const MAX_BLOCKS: usize = 20_000;

/// A list item whose first leaf is not made yet: its number when ordered, and for a task item its
/// state and the byte that holds it.
type OpenItem = (Option<u64>, Option<(bool, u32)>);

/// A leaf being gathered.
struct Leaf {
    kind: BlockKind,
    task_at: Option<u32>,
    text: String,
    spans: Vec<(Range<u32>, Inline)>,
    links: Vec<(Range<u32>, Arc<str>)>,
    /// The link being read: where its text starts, its target, and whether it is a wiki link
    /// written `[[Title|target]]` (the parser gives the Title as its destination).
    link: Option<(u32, Arc<str>, bool)>,
    /// The paragraph's picture is a transclusion, `![[target]]`.
    embed: bool,
    open: Vec<(Inline, u32)>,
    start: u32,
    /// The picture of a paragraph that holds one, while it holds nothing else.
    image: Option<Arc<str>>,
    other: bool,
}

impl Leaf {
    fn new(kind: BlockKind, start: u32) -> Leaf {
        Leaf {
            kind,
            task_at: None,
            text: String::new(),
            spans: Vec::new(),
            links: Vec::new(),
            link: None,
            embed: false,
            open: Vec::new(),
            start,
            image: None,
            other: false,
        }
    }

    fn push(&mut self, s: &str) {
        self.text.push_str(s);
    }

    fn open(&mut self, style: Inline) {
        self.open.push((style, self.text.len() as u32));
    }

    /// Text outside code, with its mentions as links: `@slug` (letters, digits, `-` and `_`),
    /// not right after a letter, a digit or `_`, so an e-mail address stays plain; none inside a
    /// link.
    fn push_text(&mut self, s: &str) {
        if self.link.is_some() || !s.contains('@') {
            return self.push(s);
        }
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let mut rest = s;
        while let Some(at) = rest.find('@') {
            let before = rest[..at]
                .chars()
                .next_back()
                .or_else(|| self.text.chars().next_back());
            let slug: usize = rest[at + 1..]
                .chars()
                .take_while(|c| word(*c) || *c == '-')
                .map(char::len_utf8)
                .sum();
            self.push(&rest[..at]);
            if slug == 0 || before.is_some_and(word) {
                self.push("@");
                rest = &rest[at + 1..];
                continue;
            }
            let a = self.text.len() as u32;
            self.push(&rest[at..at + 1 + slug]);
            let b = self.text.len() as u32;
            self.spans.push((a..b, Inline::Link));
            self.links
                .push((a..b, Arc::from(&rest[at + 1..at + 1 + slug])));
            rest = &rest[at + 1 + slug..];
        }
        self.push(rest);
    }

    /// A link ends: its text is what was pushed since it opened. A wiki link written
    /// `[[Title|target]]` shows its Title and leads to its target.
    fn close_link(&mut self) {
        let Some((a, dest, swapped)) = self.link.take() else {
            return;
        };
        let a = (a as usize).min(self.text.len());
        let target: Arc<str> = if swapped {
            let target: Arc<str> = Arc::from(self.text[a..].trim());
            self.text.truncate(a);
            self.text.push_str(&dest);
            target
        } else {
            dest
        };
        let b = self.text.len() as u32;
        if (a as u32) < b && !target.is_empty() {
            self.links.push((a as u32..b, target));
        }
    }

    fn close(&mut self, style: Inline) {
        if let Some(i) = self.open.iter().rposition(|o| o.0 == style) {
            let (_, a) = self.open.remove(i);
            let b = self.text.len() as u32;
            if a < b {
                self.spans.push((a..b, style));
            }
        }
    }
}

/// Parses `src` into blocks (CommonMark with tables, task lists and strikethrough).
pub fn parse(src: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut seen: FxHashMap<u64, u32> = FxHashMap::default();
    let mut leaf: Option<Leaf> = None;
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut quote = 0u8;
    let mut item: Option<OpenItem> = None;
    let mut table_head = false;
    let mut cells: Vec<Range<u32>> = Vec::new();
    let mut cell_start: Option<u32> = None;
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_WIKILINKS;
    let indent = |lists: &Vec<Option<u64>>| lists.len().min(255) as u8;

    let finish = |leaf: Leaf,
                  end: u32,
                  indent: u8,
                  quote: u8,
                  out: &mut Vec<Block>,
                  seen: &mut FxHashMap<u64, u32>| {
        let mut l = leaf;
        while let Some((style, _)) = l.open.last().copied() {
            l.close(style);
        }
        let kind = match (&l.kind, &l.image) {
            (BlockKind::Paragraph, Some(src)) if !l.other && l.embed => BlockKind::Embed {
                target: src.clone(),
            },
            (BlockKind::Paragraph, Some(src)) if !l.other => BlockKind::Image {
                source: src.clone(),
            },
            _ => l.kind.clone(),
        };
        if matches!(kind, BlockKind::Code { .. }) && l.text.ends_with('\n') {
            l.text.pop();
        }
        if l.text.trim().is_empty() && matches!(kind, BlockKind::Paragraph | BlockKind::Html) {
            return;
        }
        let mut h = FxHasher::default();
        kind.hash(&mut h);
        l.text.hash(&mut h);
        indent.hash(&mut h);
        quote.hash(&mut h);
        let base = h.finish();
        let n = seen.entry(base).or_insert(0);
        let id = base ^ (*n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        *n += 1;
        let id = if l.links.is_empty() {
            id
        } else {
            let mut h = FxHasher::default();
            id.hash(&mut h);
            l.links.hash(&mut h);
            h.finish()
        };
        out.push(Block {
            id,
            kind,
            indent,
            quote,
            text: Arc::from(l.text),
            spans: Arc::from(l.spans),
            links: Arc::from(l.links),
            source: l.start..end,
            task_at: l.task_at,
        });
    };

    for (ev, range) in Parser::new_ext(src, opts).into_offset_iter() {
        let (a, b) = (range.start as u32, range.end as u32);
        if out.len() >= MAX_BLOCKS {
            let rest = &src[a as usize..];
            let mut l = Leaf::new(BlockKind::Paragraph, a);
            l.push(rest);
            finish(l, src.len() as u32, 0, 0, &mut out, &mut seen);
            break;
        }
        if let Event::Start(tag) = &ev
            && matches!(
                tag,
                Tag::Paragraph
                    | Tag::Heading { .. }
                    | Tag::CodeBlock(_)
                    | Tag::HtmlBlock
                    | Tag::BlockQuote(_)
                    | Tag::List(_)
                    | Tag::Item
                    | Tag::Table(_)
            )
            && let Some(l) = leaf.take()
        {
            finish(l, a, indent(&lists), quote, &mut out, &mut seen);
        }
        match ev {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    leaf = Some(item_leaf(item.take(), a));
                }
                Tag::Heading { level, .. } => {
                    let n = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                    item = None;
                    leaf = Some(Leaf::new(BlockKind::Heading(n), a));
                }
                Tag::CodeBlock(kind) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(info) => info
                            .split_whitespace()
                            .next()
                            .filter(|s| !s.is_empty())
                            .map(Arc::from),
                        CodeBlockKind::Indented => None,
                    };
                    item = None;
                    leaf = Some(Leaf::new(BlockKind::Code { lang }, a));
                }
                Tag::HtmlBlock => leaf = Some(Leaf::new(BlockKind::Html, a)),
                Tag::BlockQuote(_) => quote = quote.saturating_add(1),
                Tag::List(start) => lists.push(start),
                Tag::Item => {
                    let number = lists.last_mut().and_then(|n| {
                        let v = *n;
                        if let Some(k) = n {
                            *k += 1;
                        }
                        v
                    });
                    item = Some((number, None));
                }
                Tag::Table(_) => {}
                Tag::TableHead => {
                    table_head = true;
                    cells.clear();
                    leaf = Some(Leaf::new(BlockKind::Paragraph, a));
                }
                Tag::TableRow => {
                    table_head = false;
                    cells.clear();
                    leaf = Some(Leaf::new(BlockKind::Paragraph, a));
                }
                Tag::TableCell => {
                    if let Some(l) = leaf.as_mut() {
                        if !cells.is_empty() || cell_start.is_some() {
                            l.push("\t");
                        }
                        cell_start = Some(l.text.len() as u32);
                    }
                }
                Tag::Emphasis => {
                    if let Some(l) = leaf.as_mut() {
                        l.open(Inline::Emphasis);
                    }
                }
                Tag::Strong => {
                    if let Some(l) = leaf.as_mut() {
                        l.open(Inline::Strong);
                    }
                }
                Tag::Strikethrough => {
                    if let Some(l) = leaf.as_mut() {
                        l.open(Inline::Strike);
                    }
                }
                Tag::Link {
                    link_type,
                    dest_url,
                    ..
                } => {
                    if let Some(l) = leaf.as_mut() {
                        l.open(Inline::Link);
                        l.other = true;
                        let swapped = matches!(link_type, LinkType::WikiLink { has_pothole: true });
                        l.link = Some((l.text.len() as u32, Arc::from(&*dest_url), swapped));
                    }
                }
                Tag::Image {
                    link_type,
                    dest_url,
                    ..
                } => {
                    if let Some(l) = leaf.as_mut() {
                        if l.image.is_none() && l.text.trim().is_empty() {
                            let wiki = matches!(link_type, LinkType::WikiLink { .. });
                            l.embed = wiki;
                            l.image = Some(Arc::from(&*dest_url));
                            if matches!(link_type, LinkType::WikiLink { has_pothole: true }) {
                                l.image = None;
                                l.link = Some((l.text.len() as u32, Arc::from(""), true));
                            }
                        } else {
                            l.other = true;
                        }
                    }
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::HtmlBlock => {
                    if let Some(l) = leaf.take() {
                        finish(l, b, indent(&lists), quote, &mut out, &mut seen);
                    }
                }
                TagEnd::Item => {
                    if let Some(l) = leaf.take() {
                        finish(l, b, indent(&lists), quote, &mut out, &mut seen);
                    }
                    item = None;
                }
                TagEnd::List(_) => {
                    if let Some(l) = leaf.take() {
                        finish(l, b, indent(&lists), quote, &mut out, &mut seen);
                    }
                    lists.pop();
                }
                TagEnd::BlockQuote(_) => quote = quote.saturating_sub(1),
                TagEnd::TableCell => {
                    if let (Some(l), Some(s)) = (leaf.as_ref(), cell_start.take()) {
                        cells.push(s..l.text.len() as u32);
                    }
                }
                TagEnd::TableHead | TagEnd::TableRow => {
                    if let Some(mut l) = leaf.take() {
                        l.kind = BlockKind::TableRow {
                            head: table_head,
                            cells: Arc::from(std::mem::take(&mut cells)),
                        };
                        finish(l, b, indent(&lists), quote, &mut out, &mut seen);
                    }
                    table_head = false;
                }
                TagEnd::Emphasis => {
                    if let Some(l) = leaf.as_mut() {
                        l.close(Inline::Emphasis);
                    }
                }
                TagEnd::Strong => {
                    if let Some(l) = leaf.as_mut() {
                        l.close(Inline::Strong);
                    }
                }
                TagEnd::Strikethrough => {
                    if let Some(l) = leaf.as_mut() {
                        l.close(Inline::Strike);
                    }
                }
                TagEnd::Link => {
                    if let Some(l) = leaf.as_mut() {
                        l.close_link();
                        l.close(Inline::Link);
                    }
                }
                TagEnd::Image => {
                    if let Some(l) = leaf.as_mut()
                        && let Some((a, _, true)) = l.link.take()
                    {
                        let a = (a as usize).min(l.text.len());
                        let target: Arc<str> = Arc::from(l.text[a..].trim());
                        l.text.truncate(a);
                        l.image = Some(target);
                    }
                }
                _ => {}
            },
            Event::Text(t) => {
                let l = leaf.get_or_insert_with(|| item_leaf(item.take(), a));
                if (l.image.is_some() || l.embed) && !matches!(l.kind, BlockKind::Code { .. }) {
                    l.push(&t);
                } else {
                    if !t.trim().is_empty() {
                        l.other = true;
                    }
                    if matches!(l.kind, BlockKind::Code { .. } | BlockKind::Html) {
                        l.push(&t);
                    } else {
                        l.push_text(&t);
                    }
                }
            }
            Event::Code(t) => {
                let l = leaf.get_or_insert_with(|| Leaf::new(BlockKind::Paragraph, a));
                l.other = true;
                l.open(Inline::Code);
                l.push(&t);
                l.close(Inline::Code);
            }
            Event::Html(t) | Event::InlineHtml(t) => {
                let l = leaf.get_or_insert_with(|| Leaf::new(BlockKind::Html, a));
                l.other = true;
                l.push(&t);
            }
            Event::SoftBreak => {
                if let Some(l) = leaf.as_mut() {
                    l.push(" ");
                }
            }
            Event::HardBreak => {
                if let Some(l) = leaf.as_mut() {
                    l.push("\n");
                }
            }
            Event::Rule => {
                let mut h = FxHasher::default();
                BlockKind::Rule.hash(&mut h);
                let base = h.finish();
                let n = seen.entry(base).or_insert(0);
                let id = base ^ (*n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                *n += 1;
                out.push(Block {
                    id,
                    kind: BlockKind::Rule,
                    indent: indent(&lists),
                    quote,
                    text: Arc::from(""),
                    spans: Arc::from([]),
                    links: Arc::from([]),
                    source: a..b,
                    task_at: None,
                });
            }
            Event::TaskListMarker(done) => {
                let state = Some((done, a + 1));
                match (&mut item, leaf.as_mut()) {
                    (Some((_, task)), _) => *task = state,
                    (None, Some(l)) => {
                        if let BlockKind::Item { task, .. } = &mut l.kind {
                            *task = Some(done);
                            l.task_at = Some(a + 1);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if let Some(l) = leaf.take() {
        finish(l, src.len() as u32, 0, quote, &mut out, &mut seen);
    }
    out
}

/// The blocks of `new_src`, an edit of `old_src` whose blocks are `old` (C-126; `05ai` §3: typing
/// in a paragraph cuts that paragraph again, Enter in it makes two blocks, their neighbours
/// untouched). Only the blocks around the change are cut again: from the last block at or before
/// it that starts at the top level after a blank line, to the first such block after it that the
/// new cut gives back unchanged; every other block keeps its id and moves by the edit's length, and
/// a block of the window that did not change keeps its id too. The whole text is cut again when the
/// window cannot be bounded: link reference definitions (they reach across the document), a fence
/// or a table left open past the next few blocks, a body at the block limit.
pub fn recut(old_src: &str, old: &[Block], new_src: &str) -> Vec<Block> {
    recut_counted(old_src, old, new_src).0
}

/// [`recut`], and whether it cut only a window (false: the whole text).
fn recut_counted(old_src: &str, old: &[Block], new_src: &str) -> (Vec<Block>, bool) {
    if old.is_empty()
        || old.len() + 64 >= MAX_BLOCKS
        || has_link_definitions(old_src)
        || has_link_definitions(new_src)
    {
        return (parse(new_src), false);
    }
    let (a, b) = (old_src.as_bytes(), new_src.as_bytes());
    let mut p = common_prefix(a, b);
    while !old_src.is_char_boundary(p) || !new_src.is_char_boundary(p) {
        p -= 1;
    }
    let mut s = common_suffix(a, b, (a.len() - p).min(b.len() - p));
    while !old_src.is_char_boundary(a.len() - s) || !new_src.is_char_boundary(b.len() - s) {
        s -= 1;
    }
    let (old_end, new_end) = (a.len() - s, b.len() - s);
    if p == old_end && p == new_end {
        return (old.to_vec(), true);
    }
    let delta = new_end as i64 - old_end as i64;
    let touched = old
        .partition_point(|x| (x.source.end as usize) < p)
        .min(old.len() - 1);
    let restart = (0..=touched).rev().find(|&k| {
        old[k].source.start as usize <= p && top_level_start(old_src, &old[k]).is_some()
    });
    let (r, start) = restart.map_or((0, 0), |k| (k, old[k].source.start as usize));
    let shift = |x: &Block| -> Block {
        let mut y = x.clone();
        let m = |v: u32| (v as i64 + delta) as u32;
        y.source = m(y.source.start)..m(y.source.end);
        y.task_at = y.task_at.map(m);
        y
    };
    let mut tries = 0;
    let mut j = touched + 1;
    while j < old.len() && tries < 4 {
        let x = &old[j];
        let blank = top_level_start(old_src, x);
        if (x.source.start as usize) < old_end || blank.is_none_or(|at| at < old_end) {
            j += 1;
            continue;
        }
        tries += 1;
        let end = (x.source.end as i64 + delta) as usize;
        if end > new_src.len() || end < start || !new_src.is_char_boundary(end) {
            break;
        }
        let mut window = parse(&new_src[start..end]);
        for w in &mut window {
            let m = |v: u32| v + start as u32;
            w.source = m(w.source.start)..m(w.source.end);
            w.task_at = w.task_at.map(m);
        }
        let want = shift(x);
        if window.last().is_some_and(|w| {
            same_block(w, &want) && w.source == want.source && w.task_at == want.task_at
        }) {
            window.pop();
            return (
                assemble(old, r, j, window, p, new_end, delta, new_src.len(), shift),
                true,
            );
        }
        j += 1;
    }
    if j >= old.len() {
        let mut window = parse(&new_src[start..]);
        for w in &mut window {
            let m = |v: u32| v + start as u32;
            w.source = m(w.source.start)..m(w.source.end);
            w.task_at = w.task_at.map(m);
        }
        return (
            assemble(
                old,
                r,
                old.len(),
                window,
                p,
                new_end,
                delta,
                new_src.len(),
                shift,
            ),
            true,
        );
    }
    (parse(new_src), false)
}

/// `old[..r]`, the window's blocks, then `old[j..]` moved by `delta`. A window block that did not
/// change keeps its old id (one before the change at its old place, one after it at its old place
/// moved by `delta`); a changed one gets an id made from the edit, unique in the document.
#[expect(clippy::too_many_arguments, reason = "the parts of one splice")]
fn assemble(
    old: &[Block],
    r: usize,
    j: usize,
    mut window: Vec<Block>,
    p: usize,
    new_end: usize,
    delta: i64,
    len: usize,
    shift: impl Fn(&Block) -> Block,
) -> Vec<Block> {
    let mid = &old[r..j];
    for (k, w) in window.iter_mut().enumerate() {
        let (ws, we) = (w.source.start as usize, w.source.end as usize);
        let was = if we <= p {
            mid.iter()
                .find(|o| o.source == w.source && same_block(o, w))
        } else if ws >= new_end {
            let at = (ws as i64 - delta) as u32;
            mid.iter()
                .find(|o| o.source.start == at && same_block(o, w))
        } else {
            None
        };
        w.id = match was {
            Some(o) => o.id,
            None => {
                let mut h = FxHasher::default();
                w.kind.hash(&mut h);
                w.text.hash(&mut h);
                (p, len, k, ws).hash(&mut h);
                h.finish()
            }
        };
    }
    let mut out = Vec::with_capacity(r + window.len() + old.len() - j);
    out.extend_from_slice(&old[..r]);
    out.extend(window);
    out.extend(old[j..].iter().map(shift));
    out
}

/// Two blocks show the same thing (their ids and places aside).
fn same_block(a: &Block, b: &Block) -> bool {
    a.kind == b.kind
        && a.indent == b.indent
        && a.quote == b.quote
        && a.text == b.text
        && a.spans == b.spans
}

/// Where the blank line before block `b` begins, when `b` starts at the top level (not in a list or
/// a quote, not a table's body row) right after a blank line or at the start: there a cut can begin
/// with nothing open. `None` otherwise.
fn top_level_start(src: &str, b: &Block) -> Option<usize> {
    if b.indent != 0 || b.quote != 0 || matches!(b.kind, BlockKind::TableRow { head: false, .. }) {
        return None;
    }
    let at = b.source.start as usize;
    if at == 0 {
        return Some(0);
    }
    let before = src.as_bytes().get(..at)?;
    let nl = before.iter().rposition(|&c| c == b'\n')?;
    if !before[nl + 1..].iter().all(|c| *c == b' ' || *c == b'\t') {
        return None;
    }
    let line = before[..nl]
        .iter()
        .rposition(|&c| c == b'\n')
        .map_or(0, |i| i + 1);
    before[line..nl]
        .iter()
        .all(|c| matches!(c, b' ' | b'\t' | b'\r'))
        .then_some(line)
}

/// Whether a text holds a link reference definition (`[label]: destination` at a line's start).
fn has_link_definitions(src: &str) -> bool {
    if !src.contains("]:") {
        return false;
    }
    src.lines().any(|l| {
        let t = l.trim_start_matches(' ');
        l.len() - t.len() <= 3 && t.starts_with('[') && t.contains("]:")
    })
}

/// How many bytes two texts share at their start (compared 64 at a time).
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let n = a.len().min(b.len());
    let mut i = 0;
    while i + 64 <= n && a[i..i + 64] == b[i..i + 64] {
        i += 64;
    }
    while i < n && a[i] == b[i] {
        i += 1;
    }
    i
}

/// How many bytes, at most `max`, two texts share at their end.
fn common_suffix(a: &[u8], b: &[u8], max: usize) -> usize {
    let (la, lb) = (a.len(), b.len());
    let mut i = 0;
    while i + 64 <= max && a[la - i - 64..la - i] == b[lb - i - 64..lb - i] {
        i += 64;
    }
    while i < max && a[la - i - 1] == b[lb - i - 1] {
        i += 1;
    }
    i
}

/// The leaf of a paragraph or of text that starts: a list item's first one when an item is open.
fn item_leaf(item: Option<OpenItem>, at: u32) -> Leaf {
    match item {
        Some((number, task)) => {
            let mut l = Leaf::new(
                BlockKind::Item {
                    number,
                    task: task.map(|t| t.0),
                },
                at,
            );
            l.task_at = task.map(|t| t.1);
            l
        }
        None => Leaf::new(BlockKind::Paragraph, at),
    }
}

/// The edit that flips task item `block`'s state in `src` (the current text, which may have
/// changed since the block was cut: the block of the same id is found in it): the byte that holds
/// the state becomes `x` or a space. `None` when the block is not a task item or is no longer in
/// the text.
pub fn toggle_task(src: &str, block: &Block) -> Option<(Range<usize>, &'static str)> {
    let BlockKind::Item {
        task: Some(done), ..
    } = block.kind
    else {
        return None;
    };
    let now = parse(src).into_iter().find(|b| b.id == block.id)?;
    let at = now.task_at? as usize;
    let c = src.as_bytes().get(at)?;
    if !matches!(c, b' ' | b'x' | b'X') || src.as_bytes().get(at.wrapping_sub(1)) != Some(&b'[') {
        return None;
    }
    Some((at..at + 1, if done { " " } else { "x" }))
}

/// How Markdown blocks look: the body's and code's text styles and the colours of the parts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MdLook {
    pub body: TextStyle,
    pub mono: TextStyle,
    /// Strong and emphasised text, links, inline code, struck and secondary text.
    pub strong: u32,
    pub emphasis: u32,
    pub link: u32,
    pub code: u32,
    pub muted: u32,
    /// A code block's background, a rule's and a quote's bar.
    pub code_fill: u32,
    pub rule: u32,
}

/// What a task item's checkbox does when pressed (the card flips the state in the Record's body).
pub type TaskFn = Rc<dyn Fn(&mut World, &Block)>;

/// Copies the original source when there is no rendered text selection.
pub type CopySource = Rc<dyn Fn(&mut World)>;

/// What a host does when a link of rendered Markdown is opened, found in the World
/// (`World::set_ext`): `(world, node, target)`, `node` being the text or the link's control,
/// whose item says where the text sits. With one installed, a press on a link in the text itself
/// opens it (the character under the point: `World::label_byte_at`), and a block with links
/// shows a control per link under its text — the keyboard's way: one Tab stop each; Enter, Space
/// or a press opens it. With none, links are colour only.
#[expect(
    clippy::type_complexity,
    reason = "a host's callback, spelled where it is installed"
)]
pub struct OpenLink(pub Rc<dyn Fn(&mut World, NodeIdx, &str)>);

/// Blocks a host builds itself, found in the World (`World::set_ext`): `(world, row, block,
/// look)` is asked for every transclusion, picture and code block before Content builds it, with
/// the block's row (quote bars already in it); `true` when the host built the block's content
/// under `row` (an embedded Record, a stored picture, a diagram), `false` to leave it to Content.
#[expect(
    clippy::type_complexity,
    reason = "a host's callback, spelled where it is installed"
)]
pub struct BlockHook(pub Rc<dyn Fn(&mut World, NodeIdx, &Block, &MdLook) -> bool>);

/// The colour spans of a block's inline styles.
fn colours(b: &Block, look: &MdLook) -> Option<crate::text::Spans> {
    if b.spans.is_empty() {
        return None;
    }
    let v: Vec<(Range<usize>, u32)> = b
        .spans
        .iter()
        .map(|(r, s)| {
            let c = match s {
                Inline::Strong => look.strong,
                Inline::Emphasis => look.emphasis,
                Inline::Code => look.code,
                Inline::Link => look.link,
                Inline::Strike => look.muted,
            };
            (r.start as usize..r.end as usize, c)
        })
        .collect();
    Some(Arc::from(v))
}

/// The faces of a block's inline styles: strong text bold, emphasised text italic (C-101); with
/// `all_bold`, the whole text bold (a heading, a table's head).
fn faces(b: &Block, all_bold: bool) -> Option<crate::text::Faces> {
    use crate::text::face_bits::{BOLD, ITALIC};
    let mut v: Vec<(Range<usize>, u8)> = b
        .spans
        .iter()
        .filter_map(|(r, s)| match s {
            Inline::Strong => Some((r.start as usize..r.end as usize, BOLD)),
            Inline::Emphasis => Some((r.start as usize..r.end as usize, ITALIC)),
            _ => None,
        })
        .collect();
    if all_bold && !b.text.is_empty() {
        v.push((0..b.text.len(), BOLD));
    }
    (!v.is_empty()).then(|| Arc::from(v))
}

/// The size of a heading of level `n` against the body's.
fn heading_scale(n: u8) -> f32 {
    match n {
        1 => 1.6,
        2 => 1.4,
        3 => 1.2,
        4 => 1.1,
        _ => 1.0,
    }
}

impl World {
    /// A label with fixed text and colour spans.
    pub fn rich_label(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        style: TextStyle,
        text: Arc<str>,
        spans: Option<crate::text::Spans>,
    ) -> NodeIdx {
        let n = self.label(parent, l, style, "");
        self.set_rich_text(n, text, spans);
        n
    }

    /// A line of monospace text on a grid of cells (a code block's line): tabs to the next stop,
    /// never wrapped.
    pub fn mono_label(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        style: TextStyle,
        text: &str,
    ) -> NodeIdx {
        let n = self.label(parent, l, style, text);
        if let Some(td) = self.rows.text.get_mut(&n) {
            td.mono = Some(crate::text::Mono::default());
        }
        n
    }

    /// A body's blocks under `parent`, as a column of block rows (a short body in a card).
    pub fn markdown(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        blocks: &[Block],
        look: &MdLook,
        on_task: Option<TaskFn>,
    ) -> NodeIdx {
        let col = self.node(
            parent,
            NodeKind::Box,
            LayoutStyle {
                dir: Dir::Column,
                gap: [0.0, look.body.size * 0.45],
                ..l
            },
            Visual::NONE,
        );
        for b in blocks {
            self.md_block(col, b, look, on_task.clone());
        }
        col
    }

    /// The rows of one block under `parent` (a column): text with colour spans, a code block's
    /// monospace lines on its background, a list marker or a task's checkbox before an item's
    /// text, a rule, a table row's cells, a picture shown by demand. Lists and quotes indent.
    pub fn md_block(
        &mut self,
        parent: NodeIdx,
        b: &Block,
        look: &MdLook,
        on_task: Option<TaskFn>,
    ) -> NodeIdx {
        self.md_block_in(parent, b, look, on_task, false)
    }

    /// [`World::md_block`] with its row as a chunk owner: a change of it re-encodes it alone, not
    /// what holds it (a streamed reply's growing last block in a message, C-128).
    pub fn md_block_owned(
        &mut self,
        parent: NodeIdx,
        b: &Block,
        look: &MdLook,
        on_task: Option<TaskFn>,
    ) -> NodeIdx {
        self.md_block_in(parent, b, look, on_task, true)
    }

    /// Shows block `now` in the rows [`World::md_block`] made for `was`, when only its text and
    /// inline styles changed — the same kind (a paragraph, a heading of the same level, an item of
    /// the same number and task state, or raw HTML), list and quote nesting: its label takes the
    /// new text, colours, faces and name, and nothing is made again (a streamed reply's growing
    /// block, `05aa`). `false` when the block must be made again (C-128).
    pub fn md_block_update(
        &mut self,
        row: NodeIdx,
        was: &Block,
        now: &Block,
        look: &MdLook,
    ) -> bool {
        let same_shape = was.kind == now.kind && was.indent == now.indent && was.quote == now.quote;
        if !was.links.is_empty() || !now.links.is_empty() {
            return false;
        }
        if !same_shape
            || !matches!(
                now.kind,
                BlockKind::Paragraph
                    | BlockKind::Html
                    | BlockKind::Heading(_)
                    | BlockKind::Item { .. }
            )
            || !self.rows.is_live(row)
        {
            return false;
        }
        let kids: Vec<NodeIdx> = self.rows.children(row).collect();
        let Some(&label) = kids.last() else {
            return false;
        };
        if !self.rows.text.contains_key(&label) {
            return false;
        }
        self.set_rich_text(label, now.text.clone(), colours(now, look));
        self.set_text_faces(label, faces(now, matches!(now.kind, BlockKind::Heading(_))));
        match &now.kind {
            BlockKind::Heading(_) => self.semantics(
                label,
                Semantics {
                    role: Role::Label,
                    name: Some(now.text.clone()),
                    ..Default::default()
                },
            ),
            BlockKind::Item {
                task: Some(done), ..
            } => {
                if let Some(&mark) = kids.get(kids.len().wrapping_sub(2)) {
                    self.semantics(
                        mark,
                        Semantics {
                            role: Role::CheckBox,
                            name: Some(now.text.clone()),
                            checked: Some(*done),
                            ..Default::default()
                        },
                    );
                }
            }
            _ => {}
        }
        true
    }

    /// A press on the text `t` of block `b` opens the link under the point, where a host opens
    /// links: `t` shows `b`'s text from byte `offset` on. Only the links that reach into the
    /// text are kept; a text with none takes no press.
    fn md_link_press(&mut self, t: NodeIdx, b: &Block, offset: u32) {
        let Some(open) = self.ext::<OpenLink>() else {
            return;
        };
        let end = offset + self.rows.text.get(&t).map_or(0, |td| td.text.len() as u32);
        let links: Vec<(Range<u32>, Arc<str>)> = b
            .links
            .iter()
            .filter(|(r, _)| r.start < end && r.end > offset)
            .cloned()
            .collect();
        if links.is_empty() {
            return;
        }
        let h = self.rows.handlers.entry(t).or_default();
        h.press = Some(Rc::new(
            move |w: &mut World,
                  n: NodeIdx,
                  point: [f32; 2],
                  _clicks: u8,
                  _mods: lince_wire::Mods| {
                let Some(byte) = w.label_byte_at(n, point) else {
                    return;
                };
                let byte = byte as u32 + offset;
                if let Some((_, target)) = links.iter().find(|(r, _)| r.contains(&byte)) {
                    (open.0)(w, n, target);
                }
            },
        ));
        let item = self.rows.item[t as usize];
        self.hit_dirty.insert(item);
    }

    fn md_block_in(
        &mut self,
        parent: NodeIdx,
        b: &Block,
        look: &MdLook,
        on_task: Option<TaskFn>,
        owned: bool,
    ) -> NodeIdx {
        let indent = b.indent.saturating_sub(1) as f32 * look.body.size * 1.2;
        let mut row_l = LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .gap(look.body.size * 0.4);
        row_l.padding[0] = indent;
        let row = if owned {
            self.owner_node(parent, NodeKind::Box, row_l, Visual::NONE)
        } else {
            self.node(parent, NodeKind::Box, row_l, Visual::NONE)
        };
        for _ in 0..b.quote.min(4) {
            self.node(
                row,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fixed(3.0))
                    .h(Sizing::Fill(1.0)),
                Visual {
                    fill: look.rule,
                    ..Visual::NONE
                },
            );
        }
        let fill = LayoutStyle::default().w(Sizing::Fill(1.0));
        if matches!(
            b.kind,
            BlockKind::Embed { .. } | BlockKind::Image { .. } | BlockKind::Code { .. }
        ) && let Some(hook) = self.ext::<BlockHook>()
            && (hook.0)(self, row, b, look)
        {
            return row;
        }
        let (outer, row) = match self.ext::<OpenLink>().filter(|_| !b.links.is_empty()) {
            Some(open) => {
                let col = self.node(
                    row,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
                    Visual::NONE,
                );
                let text = self.node(
                    col,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.0))
                        .gap(look.body.size * 0.4),
                    Visual::NONE,
                );
                let links = self.node(
                    col,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.0)).gap(1.0),
                    Visual::NONE,
                );
                for (range, target) in b.links.iter() {
                    let shown = b
                        .text
                        .get(range.start as usize..range.end as usize)
                        .unwrap_or_default();
                    let caption = if shown == &**target {
                        format!("\u{2197} {target}")
                    } else {
                        format!("\u{2197} {shown} \u{00B7} {target}")
                    };
                    let n = self.label(
                        links,
                        LayoutStyle::default(),
                        TextStyle {
                            size: (look.body.size * 0.85).round(),
                            colour: look.link,
                            ..look.body
                        },
                        &caption,
                    );
                    self.semantics(
                        n,
                        Semantics {
                            role: Role::Button,
                            name: Some(Arc::from(format!("Open {target}"))),
                            ..Default::default()
                        },
                    );
                    let (open, target) = (open.clone(), target.clone());
                    self.on_click(
                        n,
                        crate::rows::Action::Fn(Rc::new(move |w: &mut World, n| {
                            (open.0)(w, n, &target)
                        })),
                    );
                    let h = self.rows.handlers.entry(n).or_default();
                    h.focusable = true;
                    h.cursor = lince_wire::CursorShape::Pointer;
                }
                (row, text)
            }
            None => (row, row),
        };
        match &b.kind {
            BlockKind::Paragraph | BlockKind::Html => {
                let t = self.rich_label(row, fill, look.body, b.text.clone(), colours(b, look));
                self.set_text_faces(t, faces(b, false));
                self.semantics(
                    t,
                    Semantics {
                        role: Role::Label,
                        ..Default::default()
                    },
                );
                self.md_link_press(t, b, 0);
            }
            BlockKind::Heading(n) => {
                let style = TextStyle {
                    size: (look.body.size * heading_scale(*n)).round(),
                    colour: look.strong,
                    ..look.body
                };
                let t = self.rich_label(row, fill, style, b.text.clone(), colours(b, look));
                self.set_text_faces(t, faces(b, true));
                self.semantics(
                    t,
                    Semantics {
                        role: Role::Label,
                        name: Some(b.text.clone()),
                        ..Default::default()
                    },
                );
                self.md_link_press(t, b, 0);
            }
            BlockKind::Code { .. } => {
                let frame = self.node(
                    row,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .pad(look.body.size * 0.5)
                        .clip(),
                    Visual {
                        fill: look.code_fill,
                        ..Visual::NONE
                    },
                );
                for line in b.text.split('\n') {
                    let t = self.mono_label(frame, LayoutStyle::default(), look.mono, line);
                    self.semantics(
                        t,
                        Semantics {
                            role: Role::Label,
                            ..Default::default()
                        },
                    );
                }
            }
            BlockKind::Item { number, task } => {
                match task {
                    Some(done) => {
                        let mark = self.label(
                            row,
                            LayoutStyle::default(),
                            TextStyle {
                                colour: if *done { look.link } else { look.muted },
                                ..look.body
                            },
                            if *done { "\u{2611}" } else { "\u{2610}" },
                        );
                        self.semantics(
                            mark,
                            Semantics {
                                role: Role::CheckBox,
                                name: Some(b.text.clone()),
                                checked: Some(*done),
                                ..Default::default()
                            },
                        );
                        if let Some(f) = on_task {
                            let block = b.clone();
                            self.on_click(
                                mark,
                                crate::rows::Action::Fn(Rc::new(move |w: &mut World, _| {
                                    f(w, &block)
                                })),
                            );
                        }
                    }
                    None => {
                        let marker: Arc<str> = match number {
                            Some(k) => Arc::from(format!("{k}.")),
                            None => Arc::from("\u{2022}"),
                        };
                        self.label(
                            row,
                            LayoutStyle::default(),
                            TextStyle {
                                colour: look.muted,
                                ..look.body
                            },
                            &marker,
                        );
                    }
                }
                let style = match task {
                    Some(true) => TextStyle {
                        colour: look.muted,
                        ..look.body
                    },
                    _ => look.body,
                };
                let t = self.rich_label(row, fill, style, b.text.clone(), colours(b, look));
                self.set_text_faces(t, faces(b, false));
                self.semantics(
                    t,
                    Semantics {
                        role: Role::Label,
                        ..Default::default()
                    },
                );
                self.md_link_press(t, b, 0);
            }
            BlockKind::Rule => {
                self.node(
                    row,
                    NodeKind::Box,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(1.0)),
                    Visual {
                        fill: look.rule,
                        ..Visual::NONE
                    },
                );
            }
            BlockKind::TableRow { head, cells } => {
                let style = if *head {
                    TextStyle {
                        colour: look.strong,
                        ..look.body
                    }
                } else {
                    look.body
                };
                for r in cells.iter() {
                    let t: Arc<str> =
                        Arc::from(b.text.get(r.start as usize..r.end as usize).unwrap_or(""));
                    let n = self.label(row, fill, style, &t);
                    self.semantics(
                        n,
                        Semantics {
                            role: Role::Label,
                            ..Default::default()
                        },
                    );
                    self.md_link_press(n, b, r.start);
                    if *head && !t.is_empty() {
                        self.set_text_faces(
                            n,
                            Some(Arc::from([(0..t.len(), crate::text::face_bits::BOLD)])),
                        );
                    }
                }
            }
            BlockKind::Image { source } => {
                let n = self.image_source(
                    row,
                    LayoutStyle::default().w(Sizing::Fill(1.0)).h(Sizing::Fit),
                    Visual::NONE,
                    source,
                    16 << 20,
                    crate::image::ImageFit::Contain,
                );
                self.semantics(
                    n,
                    Semantics {
                        role: Role::Image,
                        name: Some(b.text.clone()),
                        ..Default::default()
                    },
                );
            }
            BlockKind::Embed { target } => {
                let t = self.label(
                    row,
                    fill,
                    TextStyle {
                        colour: look.muted,
                        ..look.body
                    },
                    &format!("![[{target}]]"),
                );
                self.semantics(
                    t,
                    Semantics {
                        role: Role::Label,
                        ..Default::default()
                    },
                );
            }
        }
        outer
    }
}

impl World {
    /// A long body's blocks as a measured virtual list (`02c` §7.2 "Long documents", C-17): only
    /// the blocks near the viewport have rows; a row is made again only when the block at its
    /// index changes (its id), so an edit rebuilds the blocks it changed. Heights are estimated
    /// from a block's length until it is laid out, corrections anchored.
    pub fn markdown_list(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        v: Visual,
        blocks: crate::reactive::Signal<Arc<[Block]>>,
        look: MdLook,
        on_task: Option<TaskFn>,
    ) -> NodeIdx {
        self.markdown_list_with_copy(parent, l, v, blocks, look, on_task, None)
    }

    /// Virtual Markdown with opt-in selection. Attach selection to each block
    /// as it materialises, including recycled rows, without taking over links.
    #[allow(
        clippy::too_many_arguments,
        reason = "the Markdown list builder with an optional source copy action"
    )]
    pub fn markdown_list_with_copy(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        v: Visual,
        blocks: crate::reactive::Signal<Arc<[Block]>>,
        look: MdLook,
        on_task: Option<TaskFn>,
        copy: Option<CopySource>,
    ) -> NodeIdx {
        use crate::reactive::RtExt;
        let selectable = copy.is_some();
        let line = (look.body.size * look.body.line_height).ceil();
        let est = estimate(line);
        let now: Arc<[Block]> = self.peek(blocks).unwrap_or_else(|| Arc::from([]));
        let first = now.clone();
        let est_now = move |i: u32| first.get(i as usize).map_or(line, &est);
        let build: crate::list::RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let row = w.owner_node(
                list,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fit)
                    .pad(look.body.size * 0.2),
                Visual::NONE,
            );
            let block = w.memo(move |w| {
                let i = w.get(index) as usize;
                w.get(blocks).get(i).cloned()
            });
            let on_task = on_task.clone();
            w.effect(move |w| {
                if let Some(b) = w.read(block) {
                    let block = w.md_block(row, &b, &look, on_task.clone());
                    if selectable {
                        w.selectable_block(list, block);
                    }
                }
            });
            row
        });
        let list = self.list(
            parent,
            l,
            v,
            crate::list::ListDef {
                count: now.len() as u32,
                row_h: line * 2.0,
                estimate: Some(&est_now),
            },
            build,
        );
        if let Some(copy) = copy {
            self.copyable_text(list, move |w| copy(w));
        }
        let made = std::cell::Cell::new(Some(now));
        self.effect(move |w| {
            let b = w.get(blocks);
            if made.take().is_some_and(|m| Arc::ptr_eq(&m, &b)) {
                return;
            }
            w.set_list_count(list, b.len() as u32);
            let est = estimate(line);
            let b2 = b.clone();
            w.set_list_estimate(
                list,
                Rc::new(move |i: u32| b2.get(i as usize).map_or(line, &est)),
            );
        });
        list
    }
}

/// A block's height before it is laid out: its lines at about 70 characters each.
fn estimate(line: f32) -> impl Fn(&Block) -> f32 + Clone {
    move |b: &Block| {
        let lines = match &b.kind {
            BlockKind::Code { .. } => b.text.lines().count().max(1) as f32 + 1.0,
            BlockKind::Rule => 1.0,
            BlockKind::Image { .. } | BlockKind::Embed { .. } => 8.0,
            _ => (b.text.chars().count() as f32 / 70.0).ceil().max(1.0),
        };
        lines * line + line * 0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(b: &Block) -> Vec<(String, String)> {
        b.links
            .iter()
            .map(|(r, t)| {
                (
                    b.text[r.start as usize..r.end as usize].to_string(),
                    t.to_string(),
                )
            })
            .collect()
    }

    #[test]
    fn links_carry_their_targets_in_every_form() {
        let blocks = parse(
            "See [the plan](r_1), <https://example.org/a>, [[notes]], [[The title|r_2]] and @ana-b, not name@example.com or `@code`.",
        );
        assert_eq!(blocks.len(), 1);
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            links(&blocks[0]),
            vec![
                pair("the plan", "r_1"),
                pair("https://example.org/a", "https://example.org/a"),
                pair("notes", "notes"),
                pair("The title", "r_2"),
                pair("@ana-b", "ana-b")
            ]
        );
        assert!(
            blocks[0]
                .text
                .contains("The title and @ana-b, not name@example.com"),
            "{}",
            blocks[0].text
        );
        assert_ne!(parse("[a](x)")[0].id, parse("[a](y)")[0].id);
        assert!(parse("plain text")[0].links.is_empty());
    }

    #[test]
    fn a_paragraph_that_is_only_a_transclusion_is_an_embed() {
        assert_eq!(kinds(&parse("![[r_1]]")), ["embed(r_1)"]);
        assert_eq!(kinds(&parse("![[Shown|r_2]]")), ["embed(r_2)"]);
        assert_eq!(kinds(&parse("![alt](pic.png)")), ["img(pic.png):alt"]);
    }

    fn kinds(blocks: &[Block]) -> Vec<String> {
        blocks
            .iter()
            .map(|b| match &b.kind {
                BlockKind::Paragraph => format!("p:{}", b.text),
                BlockKind::Heading(n) => format!("h{n}:{}", b.text),
                BlockKind::Code { lang } => {
                    format!("code({}):{}", lang.as_deref().unwrap_or(""), b.text)
                }
                BlockKind::Item { number, task } => {
                    format!("item({number:?},{task:?},{}):{}", b.indent, b.text)
                }
                BlockKind::Rule => "rule".into(),
                BlockKind::TableRow { head, cells } => {
                    format!("row({head},{}):{}", cells.len(), b.text)
                }
                BlockKind::Image { source } => format!("img({source}):{}", b.text),
                BlockKind::Embed { target } => format!("embed({target})"),
                BlockKind::Html => format!("html:{}", b.text),
            })
            .collect()
    }

    #[test]
    fn blocks_of_a_body() {
        let src = "# Title\n\nSome *soft* and **strong** text with `code` and a [link](x).\n\n- one\n- [ ] two\n- [x] three\n\n1. first\n2. second\n\n```rust\nfn main() {}\n```\n\n---\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n![a cat](cat.png)\n";
        let blocks = parse(src);
        assert_eq!(
            kinds(&blocks),
            vec![
                "h1:Title",
                "p:Some soft and strong text with code and a link.",
                "item(None,None,1):one",
                "item(None,Some(false),1):two",
                "item(None,Some(true),1):three",
                "item(Some(1),None,1):first",
                "item(Some(2),None,1):second",
                "code(rust):fn main() {}",
                "rule",
                "row(true,2):a\tb",
                "row(false,2):1\t2",
                "img(cat.png):a cat",
            ]
        );
        let p = &blocks[1];
        let styled: Vec<(&str, Inline)> = p
            .spans
            .iter()
            .map(|(r, s)| (&p.text[r.start as usize..r.end as usize], *s))
            .collect();
        assert_eq!(
            styled,
            vec![
                ("soft", Inline::Emphasis),
                ("strong", Inline::Strong),
                ("code", Inline::Code),
                ("link", Inline::Link)
            ]
        );
        assert!(
            src[blocks[7].source.start as usize..blocks[7].source.end as usize]
                .starts_with("```rust")
        );
    }

    /// An edit gives a new id only to the block it changed; equal blocks get different ids.
    #[test]
    fn ids_are_stable_across_edits() {
        let a = parse("One.\n\nTwo.\n\nThree.\n\nTwo.\n");
        let b = parse("One.\n\nTwo!\n\nThree.\n\nTwo.\n");
        assert_eq!(a.len(), 4);
        assert_ne!(a[1].id, a[3].id, "equal blocks, different ids");
        assert_eq!(a[0].id, b[0].id);
        assert_ne!(a[1].id, b[1].id, "the edited block");
        assert_eq!(a[2].id, b[2].id);
    }

    /// A task item's state is flipped in the source, in place.
    #[test]
    fn a_task_is_toggled_in_the_source() {
        let src = "- [ ] buy milk\n- [x] call\n";
        let blocks = parse(src);
        let (r, s) = toggle_task(src, &blocks[0]).expect("a task");
        let mut t = src.to_string();
        t.replace_range(r, s);
        assert_eq!(t, "- [x] buy milk\n- [x] call\n");
        let (r, s) = toggle_task(src, &blocks[1]).expect("a task");
        let mut t = src.to_string();
        t.replace_range(r, s);
        assert_eq!(t, "- [ ] buy milk\n- [ ] call\n");
    }

    /// C-126: a re-cut around an edit gives what a whole cut gives (ids aside), over hundreds of
    /// random edits of a body with every kind of block — fences and tables opened and closed, lists,
    /// quotes, blank lines added and removed — and the blocks it did not change keep their ids.
    #[test]
    fn a_recut_matches_a_whole_cut_and_keeps_the_ids_it_did_not_change() {
        let mut text = String::new();
        for i in 0..60 {
            text.push_str(match i % 12 {
                0 => "# Heading\n\n",
                1 => "A paragraph with *emphasis* and `code`.\n\n",
                2 => "- one\n- [ ] two\n  - nested\n\n",
                3 => "```rust\nfn main() {}\n```\n\n",
                4 => "> quoted\n> more\n\n",
                5 => "| a | b |\n|---|---|\n| 1 | 2 |\n\n",
                6 => "---\n\n",
                7 => "1. first\n2. second\n\n",
                8 => "![a cat](cat.png)\n\n",
                9 => "Setext\n===\n\n",
                10 => "Lazy line\ncontinued here\n\n",
                _ => "Plain words again.\n\n",
            });
        }
        let snippets = [
            "x", " ", "\n", "\n\n", "```", "- ", "# ", "> ", "|", "*", "1. ", "---\n", "[ ] ", "é",
            "===\n", "    ",
        ];
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let mut blocks = parse(&text);
        let mut windowed = 0u32;
        for step in 0..400 {
            let mut at = next(text.len() + 1);
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            let mut new = text.clone();
            if next(3) == 0 && at < text.len() {
                let mut end = (at + 1 + next(20)).min(text.len());
                while !text.is_char_boundary(end) {
                    end += 1;
                }
                new.replace_range(at..end, "");
            } else {
                new.insert_str(at, snippets[next(snippets.len())]);
            }
            let (got, w) = recut_counted(&text, &blocks, &new);
            windowed += w as u32;
            let want = parse(&new);
            assert_eq!(
                got.len(),
                want.len(),
                "step {step}: block count after editing at {at}"
            );
            for (g, w) in got.iter().zip(&want) {
                assert!(
                    same_block(g, w) && g.source == w.source && g.task_at == w.task_at,
                    "step {step}: {g:?} != {w:?}"
                );
            }
            let ids: std::collections::HashSet<u64> = got.iter().map(|b| b.id).collect();
            assert_eq!(ids.len(), got.len(), "step {step}: ids stay unique");
            if w {
                for (g, o) in got
                    .iter()
                    .zip(&blocks)
                    .take_while(|(_, o)| (o.source.end as usize) + 2 < at)
                {
                    assert!(
                        g.id == o.id || !same_block(g, o),
                        "step {step}: an unchanged block before the change kept its id"
                    );
                }
            }
            text = new;
            blocks = got;
        }
        assert!(
            windowed > 200,
            "most edits re-cut only around the change: {windowed}"
        );
    }

    /// Nested lists indent; quotes count their depth.
    #[test]
    fn nesting() {
        let blocks = parse("- a\n  - b\n    - c\n\n> quoted\n> > deeper\n");
        let ind: Vec<(u8, u8)> = blocks.iter().map(|b| (b.indent, b.quote)).collect();
        assert_eq!(ind, vec![(1, 0), (2, 0), (3, 0), (0, 1), (0, 2)]);
    }
}
