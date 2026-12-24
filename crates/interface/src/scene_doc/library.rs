use lince_workspace::scene::library as view;
use nucleus::canvas::scene::{DefinitionKind, Pin, Scene};
use store::workspace_scene::library::{Catalog, Review, Status};

use std::path::Path;

use super::{Folder, NO_FOLDER, Session};

pub(super) fn parts_library(path: &Path) -> std::io::Result<()> {
    use nucleus::canvas::scene::{DocumentId, Part, RootId, Slot};
    #[derive(serde::Deserialize)]
    struct Sample {
        document: DocumentId,
        root: RootId,
        parts: Vec<Part>,
        slots: Vec<Slot>,
    }
    if path.try_exists()? {
        return Ok(());
    }
    let sample: Sample =
        serde_json::from_slice(include_bytes!("../../fixtures/showoff-parts.json"))?;
    let scene = Scene {
        document: sample.document,
        root: sample.root,
        canvas: None,
        parts: sample.parts.into(),
        slots: sample.slots.into(),
    };
    match store::workspace_scene::save(path, &scene, None) {
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        result => result.map(|_| ()),
    }
}

#[derive(Default)]
pub(super) struct State {
    source: Option<Catalog>,
    reviewed: Option<(Pin, Review)>,
    applied: bool,
    local: Option<Pin>,
}

fn pin(p: &Pin) -> view::Pin {
    view::Pin {
        document: p.document.as_str().into(),
        part: p.part.as_str().into(),
        revision: p.revision.as_str().into(),
    }
}

fn kind(k: &DefinitionKind) -> view::Kind {
    match k {
        DefinitionKind::Part => view::Kind::Part,
        DefinitionKind::Material { grade } => view::Kind::Material {
            grade: grade.as_str().into(),
        },
        DefinitionKind::Unit { symbol } => view::Kind::Unit {
            symbol: symbol.as_str().into(),
        },
    }
}

fn locals(scene: &Scene) -> Vec<(&str, Pin)> {
    scene
        .parts
        .iter()
        .filter_map(|p| Some((p.name.as_str(), p.pin(&scene.document).ok()?)))
        .collect()
}

pub(super) fn view(s: &Session) -> view::View {
    let Some(scene) = &s.scene else {
        return view::View::default();
    };
    let state = &s.library;
    let source = state.source.as_ref().map(|c| view::Source {
        document: c.document.as_str().into(),
        revision: c.revision.as_str().into(),
        available: c
            .available()
            .map(|row| view::Entry {
                name: row.name.as_deref().unwrap_or_default().into(),
                pin: pin(&row.pin),
            })
            .collect(),
    });
    let review = state.reviewed.as_ref().map(|(_, r)| view::Review {
        items: r
            .items
            .iter()
            .map(|i| view::Item {
                pin: pin(&i.pin),
                name: i.name.as_deref().map(Into::into),
                kind: i.intrinsic.as_ref().map(kind),
                status: match &i.status {
                    Status::BringIn => view::Status::BringIn,
                    Status::Reuse => view::Status::Reuse,
                    Status::Unavailable(reason) => {
                        view::Status::Unavailable(reason.as_str().into())
                    }
                },
                conflicts: i.conflicts.iter().map(pin).collect(),
            })
            .collect(),
        complete: r.complete(),
        applied: state.applied,
    });
    let local = locals(scene)
        .into_iter()
        .map(|(name, p)| view::Entry {
            name: name.into(),
            pin: pin(&p),
        })
        .collect();
    let inspected = state
        .local
        .as_ref()
        .and_then(|p| scene.definition(p).map(|d| (p, d)))
        .map(|(p, d)| view::Inspected {
            name: d.name.as_str().into(),
            kind: kind(&d.intrinsic),
            pin: pin(p),
            requires: d
                .requires
                .iter()
                .filter_map(|dep| {
                    scene
                        .definition(dep)
                        .map(|child| (child.name.as_str().into(), kind(&child.intrinsic), pin(dep)))
                })
                .collect(),
            can_require: s
                .selected
                .as_ref()
                .and_then(|h| scene.slot(h))
                .is_some_and(|slot| slot.source.is_none() && slot.pin(&scene.document) != *p),
            local_only: d.local_only,
        });
    view::View {
        source,
        review,
        local,
        inspected,
    }
}

fn forget_source(state: &mut State) {
    state.source = None;
    state.reviewed = None;
    state.applied = false;
}

pub(super) fn run(
    s: &mut Session,
    action: &view::Action,
    folder: Option<Folder>,
    parts: Option<&Path>,
) -> Result<String, String> {
    let scene = s.scene.as_mut().ok_or(view::NO_DESTINATION)?;
    match action {
        view::Action::Example => {
            forget_source(&mut s.library);
            let path = parts.ok_or(view::NO_EXAMPLE)?;
            parts_library(path).map_err(|e| view::source_unavailable(&e.to_string()))?;
            let source =
                Catalog::open(path).map_err(|e| view::source_unavailable(&e.to_string()))?;
            let count = source.available().count();
            s.library.source = Some(source);
            Ok(view::choose(count))
        }
        view::Action::Browse => {
            forget_source(&mut s.library);
            let folder = folder.ok_or(NO_FOLDER)?;
            let source = Catalog::open(&folder.path)
                .map_err(|e| view::source_unavailable(&e.to_string()))?;
            let count = source.available().count();
            s.library.source = Some(source);
            Ok(view::choose(count))
        }
        view::Action::Review(place) => {
            let source = s.library.source.as_ref().ok_or(view::BROWSE_FIRST)?;
            let chosen = source
                .available()
                .nth(*place)
                .map(|row| row.pin.clone())
                .ok_or(view::NO_DEFINITION)?;
            let review = match source.preview(&chosen, scene) {
                Ok(review) => review,
                Err(e) => {
                    forget_source(&mut s.library);
                    return Err(e.to_string());
                }
            };
            let complete = review.complete();
            s.library.reviewed = Some((chosen, review));
            s.library.applied = false;
            Ok(if complete {
                view::REVIEW
            } else {
                view::REVIEW_INCOMPLETE
            }
            .into())
        }
        view::Action::Import => {
            let source = s.library.source.as_ref().ok_or(view::BROWSE_FIRST)?;
            let (chosen, review) = s.library.reviewed.as_ref().ok_or(view::REVIEW_FIRST)?;
            let before = scene.clone();
            let count = match source.import(chosen, scene, review) {
                Ok(count) => count,
                Err(e) => {
                    forget_source(&mut s.library);
                    return Err(e.to_string());
                }
            };
            let reused = review.items.len().saturating_sub(count);
            s.library.local = Some(chosen.clone());
            s.library.applied = true;
            if count > 0 {
                s.remember(before);
            }
            Ok(view::imported(count, reused))
        }
        view::Action::Inspect(place) => {
            let chosen = locals(scene)
                .into_iter()
                .nth(*place)
                .map(|(_, p)| p)
                .ok_or(view::NO_DEFINITION)?;
            s.library.local = Some(chosen);
            Ok(view::INSPECTING.into())
        }
        view::Action::Place | view::Action::Require | view::Action::SetLocalOnly(_) => {
            let chosen = s.library.local.as_ref().ok_or(view::INSPECT_FIRST)?;
            let before = scene.clone();
            let said = match action {
                view::Action::Place => {
                    s.selected = Some(scene.place_definition(chosen)?);
                    view::PLACED
                }
                view::Action::Require => {
                    scene.require_definition(
                        s.selected.as_ref().ok_or(view::SELECT_FIRST)?,
                        chosen,
                    )?;
                    view::REQUIRED
                }
                view::Action::SetLocalOnly(local) => {
                    scene.set_local_only(chosen, *local)?;
                    view::PERMISSION
                }
                _ => return Err(view::NO_DEFINITION.into()),
            };
            if *scene != before {
                s.remember(before);
            }
            Ok(said.into())
        }
    }
}
