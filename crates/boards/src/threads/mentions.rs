use lince_content::bus::RecordId;
use std::ops::Range;

pub const OPTIONS: u32 = 12;
pub const MAX_MENTIONS: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub range: Range<usize>,
    pub record: RecordId,
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_'
}

pub fn query_at(text: &str, caret: usize, links: &[Link]) -> Option<Range<usize>> {
    let before = text.get(..caret)?;
    let start = before.rfind('@')?;
    if before[..start]
        .chars()
        .next_back()
        .is_some_and(|c| !c.is_whitespace() && !"([{".contains(c))
    {
        return None;
    }
    if !before[start + 1..].chars().all(word_char) {
        return None;
    }
    if links
        .iter()
        .any(|l| l.range.start <= start && start < l.range.end)
    {
        return None;
    }
    let mut open = 0usize;
    let mut chars = before[..start].chars().peekable();
    while let Some(c) = chars.next() {
        if c == '`' {
            let mut n = 1;
            while chars.peek() == Some(&'`') {
                n += 1;
                chars.next();
            }
            if open == 0 {
                open = n;
            } else if open == n {
                open = 0;
            }
        }
    }
    (open == 0).then_some(start..caret)
}

pub fn reconcile(links: &mut Vec<Link>, old: &str, new: &str) {
    if old == new || links.is_empty() {
        return;
    }
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let suffix: usize = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let end = old.len() - suffix;
    let delta = new.len() as isize - old.len() as isize;
    links.retain_mut(|l| {
        if l.range.end <= prefix {
            true
        } else if l.range.start >= end {
            match (
                l.range.start.checked_add_signed(delta),
                l.range.end.checked_add_signed(delta),
            ) {
                (Some(s), Some(e)) => {
                    l.range = s..e;
                    true
                }
                _ => false,
            }
        } else {
            false
        }
    });
    links.retain(|l| {
        new.get(l.range.clone()).is_some()
            && !new[l.range.end..].chars().next().is_some_and(word_char)
    });
}

fn escaped(label: &str) -> String {
    let mut out = String::with_capacity(label.len() + 4);
    for c in label.chars() {
        if "\\[]`*_<>~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub fn encode(text: &str, links: &[Link], uid: impl Fn(RecordId) -> Option<String>) -> String {
    let mut sorted: Vec<&Link> = links
        .iter()
        .filter(|l| text.get(l.range.clone()).is_some())
        .collect();
    sorted.sort_by_key(|l| l.range.start);
    let mut out = String::with_capacity(text.len() + 32 * sorted.len());
    let mut at = 0;
    for l in sorted {
        if l.range.start < at {
            continue;
        }
        out.push_str(&text[at..l.range.start]);
        let label = &text[l.range.clone()];
        match uid(l.record) {
            Some(u) => out.push_str(&format!("[{}](record:{u})", escaped(label))),
            None => out.push_str(label),
        }
        at = l.range.end;
    }
    out.push_str(&text[at..]);
    out
}

pub fn linked_labels(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(i) = rest.find("](record:") {
        let head = &rest[..i];
        let mut depth = 0usize;
        let mut start = None;
        let chars: Vec<(usize, char)> = head.char_indices().collect();
        let mut k = chars.len();
        while k > 0 {
            k -= 1;
            let (pos, c) = chars[k];
            let escaped = k > 0 && chars[k - 1].1 == '\\';
            match c {
                ']' if !escaped => depth += 1,
                '[' if !escaped => {
                    if depth == 0 {
                        start = Some(pos);
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        if let Some(s) = start {
            let mut label = String::new();
            let mut esc = false;
            for c in head[s + 1..].chars() {
                if esc || c != '\\' {
                    label.push(c);
                    esc = false;
                } else {
                    esc = true;
                }
            }
            out.push(label);
        }
        rest = &rest[i + 9..];
    }
    out
}

pub fn inserted(slug: &str, head: &str, record: RecordId) -> String {
    if !slug.is_empty() {
        format!("@{slug}")
    } else if !head.is_empty() {
        format!("@{head}")
    } else {
        format!("@{record}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_uses_the_caret_and_ignores_email_code_and_mentions() {
        assert_eq!(query_at("@ana", 4, &[]), Some(0..4));
        assert_eq!(query_at("hi (@an", 7, &[]), Some(4..7));
        assert_eq!(
            query_at("@", 1, &[]),
            Some(0..1),
            "\"@\" alone lists Records"
        );
        for (text, caret) in [
            ("mail@host", 9),
            ("`@code", 6),
            ("```\n@code", 9),
            ("@two words", 10),
            ("hello", 5),
        ] {
            assert_eq!(query_at(text, caret, &[]), None, "{text}");
        }
        assert_eq!(
            query_at("`code` @", 8, &[]),
            Some(7..8),
            "closed code does not hide it"
        );
        let taken = [Link {
            range: 0..4,
            record: 9,
        }];
        assert_eq!(query_at("@ana", 4, &taken), None, "inside a taken mention");
    }

    #[test]
    fn links_follow_edits_and_drop_when_their_text_changes() {
        let mut links = vec![Link {
            range: 3..7,
            record: 1,
        }];
        reconcile(&mut links, "Hi @ana ok", "Oh, hi @ana ok");
        assert_eq!(
            links,
            [Link {
                range: 7..11,
                record: 1
            }],
            "an edit before moves it"
        );
        reconcile(&mut links, "Oh, hi @ana ok", "Oh, hi @ana ok!");
        assert_eq!(links[0].range, 7..11, "an edit after leaves it");
        let mut typed_on = links.clone();
        reconcile(&mut typed_on, "Oh, hi @ana ok!", "Oh, hi @anax ok!");
        assert!(typed_on.is_empty(), "a letter right after it drops it");
        let mut touched = links.clone();
        reconcile(&mut touched, "Oh, hi @ana ok!", "Oh, hi @aa ok!");
        assert!(touched.is_empty(), "its own text changed");
        let mut unicode = vec![Link {
            range: 6..10,
            record: 2,
        }];
        reconcile(&mut unicode, "ção @ana", "ç ção @ana");
        assert_eq!(
            unicode[0].range,
            9..13,
            "byte offsets across multi-byte edits"
        );
    }

    #[test]
    fn links_are_written_as_record_links_with_escapes() {
        let links = [
            Link {
                range: 6..12,
                record: 4,
            },
            Link {
                range: 17..20,
                record: 5,
            },
        ];
        let body = encode("Hello @a_b*c and @bo!", &links, |r| Some(format!("r_{r}")));
        assert_eq!(body, r"Hello [@a\_b\*c](record:r_4) and [@bo](record:r_5)!");
        assert_eq!(
            encode(
                "@x",
                &[Link {
                    range: 0..2,
                    record: 1
                }],
                |_| None
            ),
            "@x",
            "no uid: plain text"
        );
        assert_eq!(linked_labels(&body), ["@a_b*c", "@bo"]);
        assert_eq!(
            linked_labels("see [the \\[x\\]](record:r_1) and [web](https://x)"),
            ["the [x]"]
        );
    }

    #[test]
    fn taking_writes_the_short_name_else_the_title_else_the_id() {
        assert_eq!(inserted("ana", "Ana Lima", 3), "@ana");
        assert_eq!(inserted("", "Ana Lima", 3), "@Ana Lima");
        assert_eq!(inserted("", "", 3), "@3");
    }
}
