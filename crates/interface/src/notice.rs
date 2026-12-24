use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::world::World;
use lince_workspace::Workspace;
use lince_workspace::refused::{self, NoticeAction};

pub const KEPT_LINES: usize = 3;

pub struct Notices {
    components: Workspace,
    lines: RefCell<Vec<Arc<str>>>,
    text: RefCell<Arc<str>>,
    action: RefCell<Option<(Arc<str>, NoticeAction)>>,
}

impl std::fmt::Debug for Notices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Notices")
            .field("lines", &self.lines.borrow().len())
            .finish_non_exhaustive()
    }
}

pub fn install(w: &mut World, components: &Workspace) {
    let notices = Rc::new(Notices {
        components: components.clone(),
        lines: RefCell::default(),
        text: RefCell::new(Arc::from("")),
        action: RefCell::new(None),
    });
    w.set_ext(notices.clone());
    w.on_turn_end(Rc::new(move |w: &mut World| {
        if w.notices.is_empty() {
            return;
        }
        let said = std::mem::take(&mut w.notices);
        notices.say(w, said, None);
    }));
}

pub fn offer(w: &mut World, line: Arc<str>, label: &str, run: Rc<dyn Fn(&mut World)>) {
    let Some(notices) = w.ext::<Notices>() else {
        w.notices.push(line);
        return;
    };
    let mut said = std::mem::take(&mut w.notices);
    said.push(line.clone());
    notices.say(
        w,
        said,
        Some((
            line,
            NoticeAction {
                label: Arc::from(label),
                run,
            },
        )),
    );
}

pub fn lines_after(shown: &[Arc<str>], new: &[Arc<str>]) -> Vec<Arc<str>> {
    let kept = &shown[shown.len().saturating_sub(KEPT_LINES)..];
    kept.iter().chain(new).cloned().collect()
}

impl Notices {
    fn say(&self, w: &mut World, new: Vec<Arc<str>>, action: Option<(Arc<str>, NoticeAction)>) {
        let (st, m) = (self.components.refused_state(), self.components.model());
        let shown: Vec<Arc<str>> = match (st.item.get().is_some(), w.peek(st.reason)) {
            (false, _) => Vec::new(),
            (true, Some(text)) if *text == **self.text.borrow() => self.lines.borrow().clone(),
            (true, Some(text)) if !text.is_empty() => vec![text],
            (true, _) => Vec::new(),
        };
        let lines = lines_after(&shown, &new);
        if let Some(action) = action {
            *self.action.borrow_mut() = Some(action);
        }
        let offered = self
            .action
            .borrow()
            .as_ref()
            .filter(|(line, _)| lines.contains(line))
            .map(|(_, a)| a.clone());
        if offered.is_none() {
            *self.action.borrow_mut() = None;
        }
        let text: Arc<str> = Arc::from(lines.join("\n"));
        *self.lines.borrow_mut() = lines;
        *self.text.borrow_mut() = text.clone();
        refused::say(w, &st, &m, text, offered);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turns_lines_all_show_under_the_newest_earlier_ones() {
        let l = |s: &str| Arc::<str>::from(s);
        assert_eq!(lines_after(&[], &[l("a"), l("b")]), [l("a"), l("b")]);
        assert_eq!(
            lines_after(&[l("1"), l("2"), l("3"), l("4")], &[l("a")]),
            [l("2"), l("3"), l("4"), l("a")],
            "the oldest earlier line leaves"
        );
        let many: Vec<Arc<str>> = (0..9).map(|i| l(&i.to_string())).collect();
        assert_eq!(
            lines_after(&[l("x")], &many).len(),
            10,
            "a turn's own lines are never cut"
        );
    }

    #[test]
    fn lines_are_said_once_in_order_and_an_action_stays_with_its_line() {
        use lince_content::harness::{StageDouble, headless_content};
        use lince_content::rows::Role;
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().expect("fonts"))
            .expect("content");
        let mut d = StageDouble::new(c, block, [1280.0, 800.0]);
        let components = Workspace::install(d.w(), lince_workspace::Env::default());
        install(d.w(), &components);
        d.pump();
        let st = components.refused_state();
        assert!(st.item.get().is_none(), "no line, no notice");
        let poster = d.w().poster();
        poster.post(|w: &mut World| {
            w.notices.push(Arc::from("Nothing to undo."));
            w.notices
                .push(Arc::from("At most 16 workspaces can be kept."));
        });
        d.pump();
        assert!(d.w().notices.is_empty(), "taken: each is said once");
        assert_eq!(
            d.w().peek(st.reason).as_deref(),
            Some("Nothing to undo.\nAt most 16 workspaces can be kept.")
        );
        let notice = st.item.get().expect("the notice");
        d.place(
            notice,
            [400.0, 500.0],
            [refused::SIZE[0], 240.0],
            lince_content::vocab::Lod::Live,
        );
        d.pump();
        let ran = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let count = ran.clone();
        poster.post(move |w: &mut World| {
            let show = Rc::new(move |_: &mut World| {
                count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            });
            offer(
                w,
                Arc::from("Undid move of 'Kanban' in workspace 'Daily'."),
                "Show",
                show,
            );
        });
        d.pump();
        assert_eq!(st.item.get(), Some(notice));
        assert_eq!(
            d.w().peek(st.reason).as_deref(),
            Some(
                "Nothing to undo.\nAt most 16 workspaces can be kept.\nUndid move of 'Kanban' in workspace 'Daily'."
            )
        );
        poster.post(|w: &mut World| {
            w.notices.push(Arc::from(
                "Part of the undo shows after Lince starts again.",
            ))
        });
        d.pump();
        d.attach();
        d.pump();
        assert!(
            d.find(Role::Button, "Show").is_some(),
            "the action stays with its line"
        );
        assert!(
            d.find(Role::Label, refused::NOTICE).is_some(),
            "a polite region named a notice"
        );
        d.click(Role::Button, "Show").expect("pressed");
        d.pump();
        assert_eq!(ran.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!(st.item.get().is_none(), "the action closes the notice");
        poster.post(|w: &mut World| w.notices.push(Arc::from("Nothing to redo.")));
        d.pump();
        assert_eq!(d.w().peek(st.reason).as_deref(), Some("Nothing to redo."));
    }
}
