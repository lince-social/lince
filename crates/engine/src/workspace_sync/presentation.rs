use super::*;
use nucleus::canvas::{Pinned, style::Tokens};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Presentation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<Pinned>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tokens: Tokens,
}

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PresentationEdit {
    pub element: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<Geometry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation: Option<Presentation>,
}

impl Presentation {
    fn valid(&self) -> bool {
        self.group
            .as_ref()
            .is_none_or(|id| nucleus::valid_uid(id, "group"))
            && self.pinned.as_ref().is_none_or(|pin| {
                self.group.is_none()
                    && pin.anchor.iter().all(|v| (0.0..=1.0).contains(v))
                    && pin.offset.iter().all(|v| v.abs() <= 1_000_000.)
                    && (0.1..=3.0).contains(&pin.scale)
            })
            && self.tokens.iter().all(|(key, value)| {
                matches!(key.as_str(), "SandBackground" | "SandBorder")
                    && value.len() == 7
                    && value.starts_with('#')
                    && value[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
            })
    }
}

fn target(component: &Component) -> Result<Option<&str>, EngineError> {
    match component {
        Component::Builtin {
            state: ComponentState::Text { .. },
        } => Ok(None),
        Component::Builtin {
            state:
                ComponentState::Record {
                    record,
                    start_call: None,
                    ..
                },
        } => Ok(Some(record)),
        _ => Err(invalid(
            "Select only plain notes and Record cards. Review controls and Areas separately.",
        )),
    }
}

pub(super) fn validate(edits: &[PresentationEdit]) -> Result<(), EngineError> {
    let mut ids = BTreeSet::new();
    if edits.is_empty() || edits.len() > 256 {
        return Err(invalid("Choose 1–256 elements."));
    }
    for edit in edits {
        if !nucleus::valid_uid(&edit.element, "placement")
            || !ids.insert(&edit.element)
            || edit
                .record
                .as_ref()
                .is_some_and(|id| !nucleus::valid_uid(id, "r"))
            || edit.text.as_ref().is_some_and(|text| text.len() > 65536)
            || edit
                .presentation
                .as_ref()
                .is_some_and(|style| !style.valid())
            || (edit.geometry.is_none() && edit.presentation.is_none() && edit.text.is_none())
        {
            return Err(invalid(
                "Invalid or duplicate workspace presentation change.",
            ));
        }
        if let Some(geometry) = &edit.geometry {
            geometry.validate().map_err(invalid)?;
        }
    }
    Ok(())
}

impl Layout {
    pub(super) fn validate_presentation(
        &self,
        elements: &BTreeMap<&str, &Element>,
    ) -> Result<(), EngineError> {
        let mut groups = BTreeMap::new();
        for (id, style) in &self.presentation {
            let element = elements
                .get(id.as_str())
                .ok_or_else(|| invalid("Presentation requires an existing element."))?;
            if !style.valid() || *style == Presentation::default() {
                return Err(invalid(
                    "Use a valid group, screen pin or static note colour.",
                ));
            }
            if target(&element.component)?.is_some()
                && (style.pinned.is_some() || !style.tokens.is_empty())
            {
                return Err(invalid(
                    "Only plain notes support hosted pins or static colours.",
                ));
            }
            if let Some(group) = &style.group {
                *groups.entry(group).or_insert(0) += 1;
            }
        }
        if groups.values().any(|&count| count < 2) {
            return Err(invalid(
                "Select every member of a group or ungroup it first.",
            ));
        }
        Ok(())
    }

    fn style(&self, id: &str) -> Presentation {
        self.presentation.get(id).cloned().unwrap_or_default()
    }

    pub(super) fn grouped(&self, id: &str) -> bool {
        self.presentation.get(id).is_some_and(|p| p.group.is_some())
    }

    pub(super) fn retain_visible_presentation(&mut self) {
        let visible: BTreeSet<_> = self.elements.iter().map(|e| e.id.as_str()).collect();
        let hidden_groups: BTreeSet<_> = self
            .presentation
            .iter()
            .filter(|(id, _)| !visible.contains(id.as_str()))
            .filter_map(|(_, style)| style.group.clone())
            .collect();
        self.presentation.retain(|id, style| {
            visible.contains(id.as_str())
                && !style
                    .group
                    .as_ref()
                    .is_some_and(|group| hidden_groups.contains(group))
        });
        self.disabled_controls
            .retain(|id| visible.contains(id.as_str()));
    }

    pub(super) fn present(&mut self, edits: &[PresentationEdit]) -> Result<(), EngineError> {
        validate(edits)?;
        let ids: BTreeSet<_> = edits.iter().map(|e| e.element.as_str()).collect();
        let mut affected = BTreeSet::new();
        for edit in edits {
            affected.extend(self.style(&edit.element).group);
            affected.extend(edit.presentation.iter().filter_map(|p| p.group.clone()));
        }
        if self.presentation.iter().any(|(id, p)| {
            !ids.contains(id.as_str()) && p.group.as_ref().is_some_and(|g| affected.contains(g))
        }) {
            return Err(invalid("Review every affected group member together."));
        }
        let active = self
            .areas
            .keys()
            .any(|id| !self.disabled_areas.contains(id));
        let mut changed = false;
        for edit in edits {
            let element = self
                .elements
                .iter_mut()
                .find(|e| e.id == edit.element)
                .ok_or_else(|| invalid("The selected element is unavailable."))?;
            let record = target(&element.component)?;
            if record != edit.record.as_deref() {
                return Err(invalid(
                    "The selected component changed. Review the hosted revision.",
                ));
            }
            if let Some(geometry) = &edit.geometry
                && element.geometry != *geometry
            {
                if active && record.is_some() {
                    return Err(invalid(
                        "Move this Record separately to preview host Area effects.",
                    ));
                }
                element.geometry.clone_from(geometry);
                changed = true;
            }
            if let Some(value) = &edit.text {
                let Component::Builtin {
                    state: ComponentState::Text { text },
                } = &mut element.component
                else {
                    return Err(invalid("Use the Record editor for Record content."));
                };
                changed |= *text != *value;
                text.clone_from(value);
            }
            if let Some(next) = &edit.presentation
                && self.style(&edit.element) != *next
            {
                if *next == Presentation::default() {
                    self.presentation.remove(&edit.element);
                } else {
                    self.presentation.insert(edit.element.clone(), next.clone());
                }
                changed = true;
            }
        }
        if !changed {
            return Err(invalid("There are no presentation changes."));
        }
        Ok(())
    }

    pub fn compare_selection(&self, selected: &Layout) -> Result<Change, EngineError> {
        self.validate()?;
        selected.validate()?;
        if !selected.areas.is_empty()
            || !selected.disabled_areas.is_empty()
            || !selected.disabled_controls.is_empty()
            || selected.document.is_some()
        {
            return Err(invalid("Select notes and Record cards only."));
        }
        let mut edits = Vec::new();
        for item in &selected.elements {
            let before = self
                .elements
                .iter()
                .find(|e| e.id == item.id)
                .ok_or_else(|| {
                    invalid("A selection was not published here. Add new items separately.")
                })?;
            let record = target(&before.component)?.map(str::to_owned);
            let text = match (&before.component, &item.component) {
                (
                    Component::Builtin {
                        state: ComponentState::Text { text: a },
                    },
                    Component::Builtin {
                        state: ComponentState::Text { text: b },
                    },
                ) => (a != b).then(|| b.clone()),
                (a, b) if a == b => None,
                _ => return Err(invalid("Review component and Record changes separately.")),
            };
            let geometry = (before.geometry != item.geometry).then(|| item.geometry.clone());
            let old = self.style(&item.id);
            let style = selected.style(&item.id);
            let presentation = (old != style || old.group.is_some()).then_some(style);
            if geometry.is_some() || text.is_some() || presentation.is_some() {
                edits.push(PresentationEdit {
                    element: item.id.clone(),
                    record,
                    geometry,
                    text,
                    presentation,
                });
            }
        }
        let mut trial = self.clone();
        trial.present(&edits)?;
        trial.validate()?;
        Ok(Change::Presentation { edits })
    }
}
