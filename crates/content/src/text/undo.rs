use std::sync::Arc;

pub const STEPS: usize = 256;
const RUN_NS: u64 = 1_000_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    at: u32,
    removed: Arc<str>,
    inserted: Arc<str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Run {
    Typing,
    Back,
    Forward,
}

#[derive(Clone, Debug)]
pub struct TextUndo {
    undo: Vec<Step>,
    redo: Vec<Step>,
    run: Option<Run>,
    last_ns: u64,
    pub max_steps: usize,
}

impl Default for TextUndo {
    fn default() -> Self {
        TextUndo {
            undo: Vec::new(),
            redo: Vec::new(),
            run: None,
            last_ns: 0,
            max_steps: STEPS,
        }
    }
}

fn one_char(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some() && c.next().is_none()
}

impl TextUndo {
    pub fn depth(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.run = None;
    }

    pub fn record(&mut self, at: usize, removed: &str, inserted: &str, now_ns: u64) {
        if removed.is_empty() && inserted.is_empty() {
            return;
        }
        self.redo.clear();
        let at32 = at as u32;
        let near = now_ns.saturating_sub(self.last_ns) <= RUN_NS;
        self.last_ns = now_ns;
        let kind = if removed.is_empty() && one_char(inserted) && inserted != "\n" {
            Some(Run::Typing)
        } else if inserted.is_empty() && one_char(removed) {
            Some(Run::Back)
        } else {
            None
        };
        if near && let (Some(kind), Some(run), Some(last)) = (kind, self.run, self.undo.last_mut())
        {
            match (kind, run) {
                (Run::Typing, Run::Typing) => {
                    let end = last.at as usize + last.inserted.len();
                    let word_end = last.inserted.ends_with(char::is_whitespace)
                        && !inserted.starts_with(char::is_whitespace);
                    if at == end && !word_end {
                        last.inserted = Arc::from(format!("{}{inserted}", last.inserted));
                        return;
                    }
                }
                (Run::Back, Run::Back | Run::Forward) if last.inserted.is_empty() => {
                    if at + removed.len() == last.at as usize && run == Run::Back {
                        last.removed = Arc::from(format!("{removed}{}", last.removed));
                        last.at = at32;
                        return;
                    }
                    if at == last.at as usize {
                        last.removed = Arc::from(format!("{}{removed}", last.removed));
                        self.run = Some(Run::Forward);
                        return;
                    }
                }
                _ => {}
            }
        }
        self.undo.push(Step {
            at: at32,
            removed: Arc::from(removed),
            inserted: Arc::from(inserted),
        });
        self.run = kind;
        if self.undo.len() > self.max_steps {
            let over = self.undo.len() - self.max_steps;
            self.undo.drain(..over);
        }
    }

    pub fn undo(&mut self) -> Option<(usize, usize, Arc<str>)> {
        let s = self.undo.pop()?;
        self.run = None;
        let edit = (s.at as usize, s.inserted.len(), s.removed.clone());
        self.redo.push(s);
        Some(edit)
    }

    pub fn redo(&mut self) -> Option<(usize, usize, Arc<str>)> {
        let s = self.redo.pop()?;
        self.run = None;
        let edit = (s.at as usize, s.removed.len(), s.inserted.clone());
        self.undo.push(s);
        Some(edit)
    }

    pub fn remote(&mut self, at: usize, delete: usize, insert_len: usize) {
        self.run = None;
        let shift = |stack: &mut Vec<Step>, len: fn(&Step) -> usize| -> Option<usize> {
            let mut cut = None;
            for (k, s) in stack.iter_mut().enumerate().rev() {
                let (a, b) = (s.at as usize, s.at as usize + len(s));
                if at + delete <= a {
                    s.at = (a + insert_len - delete) as u32;
                } else if at >= b && !(delete == 0 && at == a) {
                } else {
                    cut = Some(k);
                    break;
                }
            }
            cut
        };
        if let Some(k) = shift(&mut self.undo, |s| s.inserted.len()) {
            self.undo.drain(..=k);
        }
        if let Some(k) = shift(&mut self.redo, |s| s.removed.len()) {
            self.redo.drain(..=k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(t: &mut String, e: (usize, usize, Arc<str>)) {
        t.replace_range(e.0..e.0 + e.1, &e.2);
    }

    #[test]
    fn typing_runs_undo_and_redo() {
        let mut h = TextUndo::default();
        let mut t = String::new();
        let mut now = 0;
        for c in "milk oat".chars() {
            let at = t.len();
            t.push(c);
            now += 100_000_000;
            h.record(at, "", &c.to_string(), now);
        }
        assert_eq!(h.depth(), (2, 0), "a step per word");
        apply(&mut t, h.undo().unwrap());
        assert_eq!(t, "milk ");
        apply(&mut t, h.undo().unwrap());
        assert_eq!(t, "", "further back, not a toggle");
        assert!(h.undo().is_none());
        apply(&mut t, h.redo().unwrap());
        assert_eq!(t, "milk ");
        h.record(5, "", "!", now + 10);
        assert_eq!(h.depth(), (2, 0));
        assert!(h.redo().is_none());
        let mut h = TextUndo::default();
        let mut t = String::from("abcdef");
        for (k, at) in [5usize, 4, 3].into_iter().enumerate() {
            let r = t[at..at + 1].to_string();
            t.replace_range(at..at + 1, "");
            h.record(at, &r, "", k as u64);
        }
        assert_eq!(t, "abc");
        assert_eq!(h.depth(), (1, 0));
        apply(&mut t, h.undo().unwrap());
        assert_eq!(t, "abcdef");
        let mut h = TextUndo::default();
        let mut t = String::from("abcdef");
        for k in 0..2u64 {
            let r = t[1..2].to_string();
            t.replace_range(1..2, "");
            h.record(1, &r, "", k);
        }
        assert_eq!((t.as_str(), h.depth()), ("adef", (1, 0)));
        apply(&mut t, h.undo().unwrap());
        assert_eq!(t, "abcdef");
    }

    #[test]
    fn a_remote_edit_moves_or_drops_steps() {
        let mut h = TextUndo::default();
        h.record(10, "", "x", 0);
        h.record(20, "old", "new", 5_000_000_000);
        h.remote(0, 0, 4);
        assert_eq!(h.undo(), Some((24, 3, Arc::from("old"))));
        h.redo();
        h.remote(23, 3, 0);
        assert_eq!(h.depth(), (0, 0));
        let mut h = TextUndo::default();
        h.record(2, "", "ab", 0);
        h.remote(9, 1, 0);
        assert_eq!(h.undo(), Some((2, 2, Arc::from(""))));
    }

    #[test]
    fn the_oldest_steps_go_past_the_limit() {
        let mut h = TextUndo::default();
        for k in 0..300u64 {
            h.record(0, "", "\n", k * 2_000_000_000);
        }
        assert_eq!(h.depth(), (STEPS, 0));
    }
}
