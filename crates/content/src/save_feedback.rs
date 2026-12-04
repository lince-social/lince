//! Save borders for editors. Only dirty fields have deadlines. The next deadline
//! wakes Content once, even when several views show the same Record.

use crate::bus::{FieldId, RecordId};
use crate::reactive::RtExt;
use crate::rows::NodeIdx;
use crate::style::VisualId;
use crate::text::session::SaveStatus;
use crate::world::{TimerId, World};
use rustc_hash::FxHashMap;

const WARNING_AFTER_NS: u64 = 10_000_000_000;
const WARNING: u32 = crate::theme::colour(crate::theme::slot::WARNING);
const ERROR: u32 = crate::theme::colour(crate::theme::slot::ERROR);

#[derive(Default)]
pub(crate) struct Feedback {
    deadlines: FxHashMap<NodeIdx, u64>,
    timer: Option<(u64, TimerId)>,
}

impl World {
    /// Show a Record field's save state on its editor. Text-session fields
    /// install this themselves. A scalar editor can keep its local input binding.
    pub fn watch_field_save(&mut self, node: NodeIdx, record: RecordId, field: FieldId) {
        self.effect(move |w| {
            let status = w.save_status_tracked(record, field);
            w.field_save_feedback(node, &status);
        });
    }

    /// Also usable by editors which keep a draft until their own save receipt.
    pub fn field_save_feedback(&mut self, node: NodeIdx, status: &SaveStatus) {
        if !self.fields.contains_key(&node) {
            return;
        }
        let colour = match status {
            SaveStatus::Dirty { since_ns } => {
                let due = since_ns.saturating_add(WARNING_AFTER_NS);
                if due > lince_wire::now_ns() {
                    let old = self.save_feedback.deadlines.insert(node, due);
                    if old != Some(due) {
                        self.schedule_save_warning();
                    }
                    self.set_save_border(node, None);
                    return;
                }
                Some(WARNING)
            }
            SaveStatus::Failed(_) => Some(ERROR),
            SaveStatus::Journaled | SaveStatus::Clean => None,
        };
        self.forget_save_deadline(node);
        self.set_save_border(node, colour);
    }

    pub(crate) fn forget_save_deadline(&mut self, node: NodeIdx) {
        if self.save_feedback.deadlines.remove(&node).is_some() {
            self.schedule_save_warning();
        }
    }

    fn schedule_save_warning(&mut self) {
        let earliest = self.save_feedback.deadlines.values().copied().min();
        if self.save_feedback.timer.map(|(due, _)| due) == earliest {
            return;
        }
        if let Some((_, timer)) = self.save_feedback.timer.take() {
            self.cancel_timer(timer);
        }
        if let Some(due) = earliest {
            let timer = self.after(due.saturating_sub(lince_wire::now_ns()), move |w| {
                w.save_feedback.timer = None;
                let now = lince_wire::now_ns().max(due);
                let expired: Vec<_> = w
                    .save_feedback
                    .deadlines
                    .extract_if(|_, at| *at <= now)
                    .collect();
                for (node, _) in expired {
                    w.set_save_border(node, Some(WARNING));
                }
                w.schedule_save_warning();
            });
            self.save_feedback.timer = Some((due, timer));
        }
    }

    fn set_save_border(&mut self, node: NodeIdx, colour: Option<u32>) {
        if let Some(field) = self.fields.get_mut(&node)
            && field.save_border != colour
        {
            field.save_border = colour;
            self.paint_dirty.insert(self.rows.boundary[node as usize]);
        }
    }

    pub(crate) fn field_visual(&mut self, node: NodeIdx, base: VisualId) -> VisualId {
        let Some(colour) = self.fields.get(&node).and_then(|f| f.save_border) else {
            return base;
        };
        let mut visual = self.styles.v_src(base);
        visual.border_colour = colour;
        visual.border = self.styles.v(base).border.max(1.0);
        self.styles
            .intern_visual_in(self.styles.scope_of(self.rows.item[node as usize]), visual)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{Body, Envelope, Receipt};
    use crate::rows::NIL;
    use crate::style::{TextStyle, Visual};
    use crate::world::{FieldBinding, tests::world};
    use lince_wire::time::test_clock;

    #[test]
    fn two_views_keep_one_deadline_and_restore_the_current_border_after_a_save() {
        let mut w = world();
        let clock = test_clock::VirtualClock::new();
        test_clock::install(Some(clock.clone()));
        let fields = [1, 1, 2].map(|field| {
            w.field(
                NIL,
                Default::default(),
                Visual::NONE,
                TextStyle {
                    face: 0,
                    size: 16.0,
                    line_height: 1.3,
                    colour: 0,
                },
                FieldBinding::Cell { record: 4, field },
                false,
            )
        });
        w.flush();
        w.edit_text(4, 1, 0, 0, "a");
        w.flush();
        let due = clock.now() + WARNING_AFTER_NS;
        assert_eq!(w.next_timer(), Some(due));
        clock.advance(WARNING_AFTER_NS - 1);
        w.edit_text(4, 1, 1, 0, "b");
        w.flush();
        assert!(!w.run_timers(clock.now()));
        clock.advance(1);
        assert!(w.run_timers(clock.now()));
        let borders = |w: &World| fields.map(|n| w.fields[&n].save_border);
        assert_eq!(borders(&w), [Some(WARNING), Some(WARNING), None]);
        assert_eq!(w.next_timer(), None);
        w.apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Receipt(Receipt::TextFailed {
                record: 4,
                field: 1,
                through: 2,
                reason: "disk unavailable".into(),
            }),
        });
        w.flush();
        assert_eq!(borders(&w), [Some(ERROR), Some(ERROR), None]);
        assert_eq!(w.field_text(fields[1]), Some("ab"));

        let base = Visual {
            border: 3.0,
            border_colour: 0xff123456,
            ..Visual::NONE
        };
        w.set_visual(fields[0], base);
        let id = w.rows.vstyle[fields[0] as usize];
        let alert = w.field_visual(fields[0], id);
        assert_eq!(w.styles.v(alert).border, 3.0);
        assert_eq!(w.styles.v(alert).border_colour, w.theme().colour(ERROR));
        w.edit_text(4, 1, 2, 0, "c");
        w.apply_envelope(&Envelope {
            stamp: 2,
            body: Body::Receipt(Receipt::Journaled {
                record: 4,
                field: 1,
                through: 3,
            }),
        });
        w.flush();
        assert_eq!(borders(&w), [None; 3]);
        assert_eq!(w.field_visual(fields[0], id), id);
        assert_eq!(w.styles.v(id), &base);
        assert_eq!(w.next_timer(), None);
        test_clock::install(None);
    }
}
