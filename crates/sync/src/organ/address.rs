use super::*;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Address {
    name: String,
    address: String,
}

impl Address {
    fn from(row: &Value) -> Self {
        Self {
            name: string(row, "head").into(),
            address: string(row, "body").into(),
        }
    }

    fn show(&self, w: &mut W, parent: Node) {
        forms::line(w, parent, &format!("{} · {}", self.name, self.address));
    }
}

#[derive(Clone, Default)]
pub(super) struct Drafts(Rc<RefCell<std::collections::HashMap<String, (Address, Address)>>>);

impl Drafts {
    pub(super) fn forget(&self, uid: &str) {
        self.0.borrow_mut().remove(uid);
    }

    pub(super) fn retain_addresses(&self, data: &Value) {
        self.0.borrow_mut().retain(|uid, (_, draft)| {
            rows(data, "organs").iter().any(|r| {
                r["uid"] == uid.as_str()
                    && r["slug"] != "local-organ"
                    && !r["contact"].is_object()
                    && Address::from(r) != *draft
            })
        });
    }
}

#[derive(Clone, Copy)]
pub(super) struct Fields {
    pub name: Node,
    pub address: Node,
}

impl Fields {
    pub(super) fn new(w: &mut W, parent: Node, row: Option<&Value>) -> Self {
        let initial = row.map(Address::from);
        let pair = row.map(|_| look::wrap_row(w, parent));
        let name_column = pair.map_or(parent, |pair| look::form_column(w, pair, 180.));
        let name = field(
            w,
            name_column,
            look::tr_text("Name"),
            initial.as_ref().map_or("", |v| &v.name),
            if row.is_some() { 8192 } else { 256 },
        );
        let address_column = pair.map_or(parent, |pair| look::form_column(w, pair, 268.));
        let address = field(
            w,
            address_column,
            look::tr_text("Address"),
            initial.as_ref().map_or("", |v| &v.address),
            if row.is_some() { 8192 } else { 2048 },
        );
        look::on_submit(w, name, move |w| w.set_focus(Some(address)));
        Self { name, address }
    }

    pub(super) fn read(&self, w: &mut W, status: Signal<Arc<str>>) -> Option<(String, String)> {
        let name = value(w, self.name);
        let address = value(w, self.address);
        for (node, input, problem) in [
            (self.name, &name, "Enter an Organ name."),
            (self.address, &address, "Enter an address."),
        ] {
            if input.trim().is_empty() {
                w.set_focus(Some(node));
                w.set(status, look::tr_text(problem).into());
                return None;
            }
        }
        Some((name, address))
    }
}

#[derive(Clone, PartialEq)]
struct Review {
    saved: Address,
    draft: Option<Address>,
}

pub(super) fn editor(
    p: &Rc<Panel>,
    w: &mut W,
    root: Node,
    row: &Value,
    snap: Signal<Value>,
    drafts: &Drafts,
) {
    section(w, root, look::tr_text("Registered address"));
    let uid = string(row, "uid").to_owned();
    let kept = drafts.0.borrow().get(&uid).cloned();
    let original = w.signal(
        kept.as_ref()
            .map_or_else(|| Address::from(row), |(base, _)| base.clone()),
    );
    let target = uid.clone();
    let latest = w.memo(move |w| {
        rows(&w.get(snap), "organs")
            .iter()
            .find(|v| v["uid"] == target && v["slug"] != "local-organ" && !v["contact"].is_object())
            .map(Address::from)
    });
    let warning = look::column(w, root, 0.);
    w.effect(move |w| {
        if let Some(address) = w.read(latest)
            && address != w.get(original)
        {
            w.untrack(|w| {
                look::paragraph(
                    w,
                    warning,
                    look::SMALL,
                    look::WARNING,
                    look::tr_text("Saved data changed. Reload replaces this draft."),
                );
            });
        }
    });
    let fields = Fields::new(w, root, Some(row));
    if let Some((_, draft)) = kept {
        w.set_field_text(fields.name, &draft.name);
        w.set_field_text(fields.address, &draft.address);
    }
    let saved = drafts.clone();
    let key = uid.clone();
    w.effect(move |w| {
        let base = w.get(original);
        let Some((name, _)) = w.field_value(fields.name) else {
            return;
        };
        let Some((address, _)) = w.field_value(fields.address) else {
            return;
        };
        let draft = Address {
            name: name.to_string(),
            address: address.to_string(),
        };
        if draft == base {
            saved.forget(&key);
        } else {
            saved.0.borrow_mut().insert(key.clone(), (base, draft));
        }
    });
    let status = p.feedback();
    let busy = p.busy;
    let review = w.signal(None::<Review>);
    let result = w.signal(Value::Null);
    let identity = uid.clone();
    let panel = p.clone();
    let commit = Rc::new(move |w: &mut W, choice: Review| {
        let mut payload = match &choice.draft {
            Some(draft) => {
                json!({"action":"edit-record-text","target":uid,"head":draft.name,"body":draft.address})
            }
            None => json!({"action":"delete-record","target":uid}),
        };
        payload["expected_address"] = json!({"head":choice.saved.name,"body":choice.saved.address});
        panel.call(w, Request::Organ(Command::Act(payload)), move |w, data| {
            w.set(result, data.clone());
            let message = if let Some(draft) = &choice.draft {
                w.set(original, draft.clone());
                format!("{} · {}", look::tr_text("Address saved"), draft.name)
            } else {
                format!(
                    "{} · {}",
                    look::tr_text("Address deleted"),
                    choice.saved.name
                )
            };
            w.set(status, message.into());
        });
    });
    let buttons = look::wrap_row(w, root);
    let [save, delete] = [
        ("Save Organ", true, look::ActionStyle::Primary),
        ("Delete Organ", false, look::ActionStyle::Destructive),
    ]
    .map(|(caption, edit, style)| {
        let submit = commit.clone();
        look::action_button(w, buttons, look::tr_text(caption), busy, style, move |w| {
            w.set(review, None);
            let Some(saved) = w.read(latest) else { return };
            let draft = if edit {
                let Some((name, address)) = fields.read(w, status) else {
                    return;
                };
                Some(Address { name, address })
            } else {
                None
            };
            let choice = Review { saved, draft };
            if edit && choice.saved == w.get(original) {
                submit(w, choice);
            } else {
                w.set(review, Some(choice));
            }
        })
    });
    look::on_submit(w, fields.address, move |w| w.set_focus(Some(save)));
    let confirm = look::stack(w, root);
    w.effect(move |w| {
        let Some(choice) = w.get(review) else { return };
        let focus = if choice.draft.is_some() { save } else { delete };
        let commit = commit.clone();
        w.untrack(|w| {
            let question = if choice.draft.is_some() {
                "Replace this saved address with your draft?"
            } else {
                "Delete this Organ Record?"
            };
            look::paragraph(
                w,
                confirm,
                look::BODY,
                look::WARNING,
                look::tr_text(question),
            );
            choice.saved.show(w, confirm);
            forms::line(w, confirm, &identity);
            if let Some(draft) = &choice.draft {
                section(w, confirm, look::tr_text("Your draft"));
                draft.show(w, confirm);
            }
            let buttons = look::wrap_row(w, confirm);
            let yes = look::action_button(
                w,
                buttons,
                look::tr_text("Confirm"),
                busy,
                look::ActionStyle::Destructive,
                move |w| {
                    if w.peek(review).flatten().as_ref() != Some(&choice) {
                        return;
                    }
                    w.set(review, None);
                    w.set_focus(Some(focus));
                    if w.read(latest).as_ref() != Some(&choice.saved)
                        || choice.draft.as_ref().is_some_and(|draft| {
                            value(w, fields.name) != draft.name
                                || value(w, fields.address) != draft.address
                        })
                    {
                        w.set(
                            status,
                            look::tr_text("The address changed. Review it again.").into(),
                        );
                        return;
                    }
                    commit(w, choice.clone());
                },
            );
            button(w, buttons, look::tr_text("Cancel"), move |w| {
                w.set(review, None);
                w.set_focus(Some(focus));
            });
            w.reveal_after_layout(yes);
        });
    });
    w.effect(move |w| {
        let data = w.get(result);
        if data.is_null() || data.as_object().is_some_and(|v| v.is_empty()) {
            return;
        }
        w.untrack(|w| {
            for warning in rows(&data, "warnings").iter().filter_map(Value::as_str) {
                forms::line(w, root, warning);
            }
            let show = w.signal(false);
            button(w, root, look::tr_text("Save details"), move |w| {
                w.set(show, !w.peek(show).unwrap_or_default())
            });
            w.effect(move |w| {
                if w.get(show) {
                    w.untrack(|w| forms::line(w, root, &pretty(&data)));
                }
            });
        });
    });
}
