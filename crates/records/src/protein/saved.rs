use super::*;
use lince_content::bus::RecordId;
use lince_controls::{icon::Icon, popup};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Saved {
    pub record: RecordId,
    pub name: Arc<str>,
    pub slug: Arc<str>,
}

impl Saved {
    pub(super) fn read(w: &mut World, record: RecordId) -> Self {
        let mut field = |key| {
            w.schema
                .id(key)
                .map(|f| w.cell(record, f).display())
                .unwrap_or_default()
        };
        let name = field("head");
        Self {
            record,
            name: if name.trim().is_empty() {
                NAME.into()
            } else {
                name
            },
            slug: field("slug"),
        }
    }

    pub(super) fn label(&self) -> String {
        if self.slug.is_empty() {
            self.name.to_string()
        } else {
            format!("{} (@{})", self.name, self.slug)
        }
    }

    pub(super) fn delete_button(
        self,
        w: &mut World,
        parent: NodeIdx,
        st: &Rc<ProteinState>,
        name: &str,
    ) {
        let st = st.clone();
        let button = popup::side_panel_icon(
            w,
            parent,
            Icon::Delete,
            "Delete saved Protein?",
            [340., 190.],
            Rc::new(move |w, popup, body| {
                look::paragraph(w, body, look::BODY, look::INK, &self.label());
                look::paragraph(
                    w,
                    body,
                    look::BODY,
                    look::MUTED,
                    "The matching Records will be kept.",
                );
                let buttons = line_row(w, body);
                look::button(w, buttons, "Cancel", move |w| popup::close(w, popup));
                let (target, s) = (self.clone(), st.clone());
                look::action_button(
                    w,
                    buttons,
                    "Delete Protein",
                    st.writing,
                    look::ActionStyle::Destructive,
                    move |w| {
                        popup::close(w, popup);
                        target.delete(w, &s);
                    },
                );
            }),
        );
        w.semantics(
            button,
            Semantics {
                role: Role::Button,
                name: Some(name.into()),
                expanded: Some(false),
                ..Default::default()
            },
        );
        look::flat_button(w, button, 0);
        kit::tip(w, button, name);
    }

    fn delete(&self, w: &mut World, st: &Rc<ProteinState>) {
        let record = self.record;
        let id = w.delete_record(record);
        w.set(st.writing, true);
        say(w, st, "Deleting…");
        let s = st.clone();
        w.on_receipt(id, move |w, result| {
            w.set(s.writing, false);
            if let Err(reason) = result {
                return say(w, &s, &reason);
            }
            if let Some(selected) = w.peek(s.selected).flatten()
                && selected.record == record
            {
                w.set(s.selected, None);
                if w.peek(s.slug)
                    .is_some_and(|slug| slug.trim() == selected.slug.as_ref())
                {
                    w.set(s.slug, Arc::from(""));
                    bump(w, s.shape[TOP]);
                }
            }
            say(w, &s, DELETED);
        });
    }
}

pub(super) fn restore(w: &mut World, item: ItemId, st: &ProteinState) {
    let slug = w.peek(st.slug).unwrap_or_default();
    let slug = slug.trim();
    if slug.is_empty() {
        return;
    }
    let sub = w.own_sub();
    let query = json!({
        "source": "record",
        "where": [{"kind_eq": "protein"}, {"quantity_gt": "0"}, {"slug_eq": slug}],
        "fields": ["uid", "head", "slug"],
        "limit": 1
    });
    w.open_query(
        item,
        sub,
        query.to_string().into(),
        SubDemand {
            live: false,
            window: 0..1,
            fields: [w.schema.id("head"), w.schema.id("slug")]
                .into_iter()
                .flatten()
                .collect(),
            keys_only: false,
        },
    );
    let selected = st.selected;
    w.effect(move |w| {
        let keys = w.sub_keys(sub);
        if w.store
            .subs
            .get(&sub)
            .is_some_and(|s| s.rev > 0 || s.closed.is_some())
        {
            w.untrack(|w| {
                if let Some(record) = keys.first().and_then(|k| w.sub_record(sub, *k))
                    && w.peek(selected) == Some(None)
                {
                    let target = Saved::read(w, record);
                    w.set(selected, Some(target));
                }
                w.unsubscribe(sub);
            });
        }
    });
}
