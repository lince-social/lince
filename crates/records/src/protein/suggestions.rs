use super::*;
use crate::queries::{PICKS, Pick, RecordQuery};
use lince_content::bus::RecordId;
use lince_content::text::keys::keysym;
use lince_content::vocab::{PopupSide, layer};
use lince_controls::dropdown;
use lince_controls::popup::{self, PopupDef};

pub struct FilterChoices {
    pub kinds: Vec<&'static str>,
    pub identity: Rc<dyn Fn(RecordId) -> Option<Arc<str>>>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Source {
    Kind,
    Assertion,
    Relation,
    Links,
    AssertionSort,
    LinkSort,
    Single,
}

impl Source {
    pub(super) fn for_path(path: &str, source: &Value) -> Option<Self> {
        match path.rsplit('/').next()? {
            "kind_eq" if source == "record" => Some(Self::Kind),
            "kind_eq" if source == "calendar" || source == "schedule" => Some(Self::Kind),
            "concept_in" => Some(if source == "record" {
                Self::Assertion
            } else {
                Self::Single
            }),
            "kinds" if path.ends_with("/links/kinds") => Some(Self::Links),
            "kind" if path.ends_with("/link/kind") => Some(Self::LinkSort),
            "kind" if path.ends_with("/relation/kind") || path.ends_with("/under/kind") => {
                Some(Self::Relation)
            }
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Kind => "Record kind",
            Self::Links => "Link types",
            Self::Relation | Self::LinkSort => "Relationship type",
            _ => "Assertion",
        }
    }
}

type Choice = (Arc<str>, Arc<str>);

struct Picker {
    field: NodeIdx,
    popup: Cell<Option<ItemId>>,
    choices: Signal<Vec<Choice>>,
    selected: Signal<Vec<Choice>>,
    source: Source,
    multiple: bool,
    st: Rc<ProteinState>,
}

impl Picker {
    fn size(&self, w: &World) -> [f32; 2] {
        let width = w.rows.lbox[self.field as usize].w.max(dropdown::MIN_WIDTH);
        let row = dropdown::row_height(w, w.rows.item[self.field as usize]);
        [width, 6. * row + 8.]
    }

    fn open(self: &Rc<Self>, w: &mut World) {
        if self.popup.get().is_some() {
            return;
        }
        let menu = self.clone();
        let closed = self.clone();
        let id = popup::open(
            w,
            self.field,
            PopupDef {
                title: format!("{} choices", self.source.label()),
                size: self.size(w),
                side: PopupSide::Below,
                layer: layer::MENU,
            },
            Rc::new(move |w, _, root| menu.menu(w, root)),
            Some(Rc::new(move |w| {
                closed.popup.set(None);
                dropdown::set_expanded(w, closed.field, false);
            })),
        );
        self.popup.set(id);
        dropdown::set_expanded(w, self.field, id.is_some());
    }

    fn close(&self, w: &mut World) {
        if let Some(id) = self.popup.get() {
            popup::close(w, id);
        }
    }

    fn pick(&self, w: &mut World, choice: Choice) {
        let mut current = w.peek(self.selected).unwrap_or_default();
        if current.iter().any(|c| c.0 == choice.0) {
            current.retain(|c| c.0 != choice.0);
        } else {
            if !self.multiple || &*choice.0 == "*" {
                current.clear();
            }
            current.retain(|c| &*c.0 != "*");
            self.st
                .labels
                .borrow_mut()
                .insert(choice.0.clone(), choice.1.clone());
            current.push(choice);
        }
        w.set(self.selected, current);
        look::sync_field(w, self.field, "");
        w.set_focus(Some(self.field));
        if let Some(id) = self.popup.get() {
            w.popup(id, self.field, self.size(w), PopupSide::Below, layer::MENU);
        }
    }

    fn value(&self, w: &mut World) -> Value {
        let mut keys: Vec<Arc<str>> = w.get(self.selected).into_iter().map(|c| c.0).collect();
        if keys.is_empty()
            && let Some((text, _)) = w.field_value(self.field)
            && !text.trim().is_empty()
        {
            keys.push(text.trim().into());
        }
        if self.source == Source::Links {
            if keys.is_empty() {
                return json!(["*"]);
            }
            return json!(keys);
        }
        if keys.len() > 1 {
            return json!(keys);
        }
        let key = keys.first().map_or("", AsRef::as_ref);
        if self.source == Source::AssertionSort {
            json!(format!("#{}", key.trim_start_matches('#')))
        } else {
            json!(key)
        }
    }

    fn search(&self, w: &mut World) {
        let Some(data) = w.ext::<FilterChoices>() else {
            return;
        };
        let (field, choices, source) = (self.field, self.choices, self.source);
        let text = look::filter_text(w, field);
        if source == Source::Kind {
            w.effect(move |w| {
                let q = w.read(text);
                let options = data
                    .kinds
                    .iter()
                    .filter_map(|&key| {
                        let name = query::title(key);
                        (key.contains(&q) || name.to_lowercase().contains(&q))
                            .then(|| (key.into(), name.into()))
                    })
                    .collect();
                w.set(choices, options);
            });
            return;
        }
        let Some(name) = w.schema.id("name") else {
            return;
        };
        let sub = w.own_sub();
        w.on_cleanup(move |w| w.unsubscribe(sub));
        let owner = w.rows.item[field as usize];
        w.effect(move |w| {
            let q = RecordQuery::Pick {
                what: Pick::Concepts,
                text: w.read(text).into(),
            }
            .to_query();
            w.untrack(|w| {
                w.open_query(
                    owner,
                    sub,
                    q,
                    SubDemand {
                        live: true,
                        window: 0..PICKS,
                        fields: Arc::from([name]),
                        keys_only: false,
                    },
                )
            });
        });
        w.effect(move |w| {
            let mut options = Vec::new();
            if source == Source::Links && w.read(text).is_empty() {
                options.push(("*".into(), "All links".into()));
            }
            for key in w.sub_keys(sub) {
                let id = w.sub_record(sub, key).unwrap_or(key);
                let title = w.cell(id, name).display();
                if !title.is_empty()
                    && let Some(uid) = (data.identity)(id)
                {
                    options.push((uid, title));
                }
            }
            w.set(choices, options);
        });
    }

    fn menu(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        self.search(w);
        let row = dropdown::row_height(w, w.rows.item[self.field as usize]);
        let list = w.node(
            parent,
            NodeKind::Scroll,
            look::column_layout().h(Sizing::Fill(1.)).pad(4.).scroll_y(),
            Visual {
                radius: look::RADIUS,
                ..look::floating_visual()
            },
        );
        look::block_input(w, list);
        w.semantics(
            list,
            Semantics {
                role: Role::List,
                name: Some(format!("{} choices", self.source.label()).into()),
                ..Default::default()
            },
        );
        let picker = self.clone();
        w.effect(move |w| {
            let options = w.get(picker.choices);
            w.untrack(|w| {
                if options.is_empty() {
                    look::label(w, list, look::SMALL, look::MUTED, crate::pick::NO_MATCHES);
                }
                for choice in options {
                    let p = picker.clone();
                    let key = choice.0.clone();
                    let title = choice.1.clone();
                    let b = look::button(w, list, &title, move |w| p.pick(w, choice.clone()));
                    w.rows.handlers.entry(b).or_default().keep_focus = true;
                    w.set_layout(
                        b,
                        LayoutStyle::default()
                            .w(Sizing::Fill(1.))
                            .min_h(row)
                            .pad_xy(8., 6.),
                    );
                    let selected = picker.selected;
                    look::flat_choice(w, b, move |w| {
                        w.with(selected, |v| v.iter().any(|c| c.0 == key))
                    });
                }
            });
        });
        let picker = self.clone();
        popup::escape_closes(
            w,
            parent,
            Rc::new(move |w| {
                w.set_focus(Some(picker.field));
                picker.close(w);
            }),
        );
    }
}

pub(super) fn picker(
    w: &mut World,
    parent: NodeIdx,
    cx: &Cx,
    path: &str,
    value: &Value,
    source: Source,
) {
    let name = source.label();
    let multiple = matches!(source, Source::Links | Source::Relation | Source::Assertion)
        || (source == Source::Kind && cx.st.draft.borrow()["source"] == "record");
    let initial: Vec<Choice> = value
        .as_array()
        .map_or_else(|| vec![value], |v| v.iter().collect())
        .into_iter()
        .filter_map(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| {
            let token = if source == Source::AssertionSort {
                s.trim_start_matches('#')
            } else {
                s
            };
            let label = match (source, token) {
                (Source::Kind, _) => query::title(token).into(),
                (Source::Links, "*") => "All links".into(),
                _ => cx
                    .st
                    .labels
                    .borrow()
                    .get(token)
                    .cloned()
                    .unwrap_or_else(|| token.into()),
            };
            (token.into(), label)
        })
        .collect();
    let root = look::column(w, parent, 4.);
    let chips = line_row(w, root);
    let bar = look::row(w, root, 2.);
    let field = look::local_input(
        w,
        bar,
        LayoutStyle::default().w(Sizing::Fill(1.)).min_w(90.),
        name,
    );
    let show = look::named_button(w, bar, "▾", &format!("Find {name}"), move |w| {
        w.set_focus(Some(field))
    });
    look::flat_button(w, show, 0);
    cx.note(path, name, field);
    kit::tip(
        w,
        field,
        if multiple {
            "Search and select one or more. Matches any selection."
        } else {
            "Search and select"
        },
    );
    let picker = Rc::new(Picker {
        field,
        popup: Cell::new(None),
        choices: w.signal(Vec::new()),
        selected: w.signal(initial),
        source,
        multiple,
        st: cx.st.clone(),
    });
    let p = picker.clone();
    w.effect(move |w| {
        for choice in w.get(p.selected) {
            let p = p.clone();
            let title = format!("{}  ×", choice.1);
            let label = format!("Remove {}", choice.1);
            let b =
                look::named_button(w, chips, &title, &label, move |w| p.pick(w, choice.clone()));
            w.set_layout(b, LayoutStyle::default().pad_xy(7., 4.));
            look::flat_button(w, b, look::TINT);
        }
    });
    let p = picker.clone();
    let path = path.to_owned();
    w.effect(move |w| {
        let value = p.value(w);
        w.untrack(|w| {
            if p.st.draft.borrow().pointer(&path) != Some(&value) {
                act(w, &p.st, &[], None, |q| {
                    *q.pointer_mut(&path).ok_or(query::MALFORMED)? = value;
                    Ok(())
                });
            }
        });
    });
    let p = picker.clone();
    let focused = w.memo(move |w| {
        w.focus_tracked()
            .is_some_and(|n| n == field || p.popup.get() == Some(w.rows.item[n as usize]))
    });
    let p = picker.clone();
    w.effect(move |w| {
        if w.read(focused) {
            w.untrack(|w| p.open(w));
        } else {
            w.untrack(|w| p.close(w));
        }
    });
    let p = picker.clone();
    w.on_cleanup(move |w| p.close(w));
    let p = picker.clone();
    w.rows.handlers.entry(field).or_default().press = Some(Rc::new(move |w, _, _, _, _| p.open(w)));
    let p = picker.clone();
    look::on_key(w, field, move |w, _, key, _| match key {
        keysym::ESCAPE if p.popup.get().is_some() => {
            p.close(w);
            true
        }
        keysym::DOWN => {
            p.open(w);
            if let Some(id) = p.popup.get()
                && let Some(first) = w.focus_order(id).first()
            {
                w.set_focus(Some(*first));
            }
            true
        }
        _ => false,
    });
    look::on_submit(w, field, move |w| {
        if picker.popup.get().is_some()
            && let Some(first) = w.peek(picker.choices).and_then(|v| v.first().cloned())
        {
            picker.pick(w, first);
        }
    });
}
