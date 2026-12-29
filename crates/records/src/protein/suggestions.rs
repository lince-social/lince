use super::*;
use crate::queries::{PICKS, Pick, RecordQuery};
use lince_content::bus::RecordId;
use lince_content::rows::NIL;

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

#[derive(Clone)]
struct Picker {
    field: NodeIdx,
    choices: Signal<Vec<Choice>>,
    selected: Signal<Vec<Choice>>,
    source: Source,
    multiple: bool,
    st: Rc<ProteinState>,
}

impl Picker {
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
        let text = w.memo(move |w| {
            w.field_value(field)
                .map(|(s, _)| s.trim().to_lowercase())
                .unwrap_or_default()
        });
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
                        live: false,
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

    fn menu(&self, w: &mut World, parent: NodeIdx) {
        self.search(w);
        let list = w.node(
            parent,
            NodeKind::Scroll,
            look::column_layout()
                .h(Sizing::Fixed(126.))
                .pad(3.)
                .scroll_y(),
            Visual {
                radius: look::RADIUS,
                ..look::floating_visual()
            },
        );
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
                    w.set_layout(b, LayoutStyle::default().w(Sizing::Fill(1.)).pad_xy(8., 6.));
                    let selected = picker.selected;
                    look::bind_button_selection(w, b, move |w| {
                        w.with(selected, |v| v.iter().any(|c| c.0 == key))
                    });
                }
            });
        });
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
    look::hover_visual(w, show, Visual::NONE, look::option_visual(true));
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
    let picker = Picker {
        field,
        choices: w.signal(Vec::new()),
        selected: w.signal(initial),
        source,
        multiple,
        st: cx.st.clone(),
    };
    let p = picker.clone();
    w.effect(move |w| {
        for choice in w.get(p.selected) {
            let p = p.clone();
            let title = format!("{}  ×", choice.1);
            let label = format!("Remove {}", choice.1);
            let b =
                look::named_button(w, chips, &title, &label, move |w| p.pick(w, choice.clone()));
            w.set_layout(b, LayoutStyle::default().pad_xy(7., 4.));
            look::hover_visual(w, b, look::option_visual(true), look::option_visual(false));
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
    let menu = kit::column(w, root, 0.);
    let open = w.memo(move |w| {
        let mut n = w.focus_tracked().unwrap_or(NIL);
        while n != NIL && w.rows.is_live(n) {
            if n == field || n == menu {
                return true;
            }
            n = w.rows.parent[n as usize];
        }
        false
    });
    let p = picker.clone();
    w.effect(move |w| {
        if w.read(open) {
            w.untrack(|w| p.menu(w, menu));
        }
    });
    look::on_submit(w, field, move |w| {
        if let Some(first) = w.peek(picker.choices).and_then(|v| v.first().cloned()) {
            picker.pick(w, first);
        }
    });
}
