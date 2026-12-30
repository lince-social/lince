use std::collections::HashMap;

use lince_content::world::World;
use lince_scene::{Pid, SceneOp, ZAt};
use lince_stage::host::Host;
use lince_stage::shell::placements::ContentRef;
use lince_stage::stage::Stage;
use lince_wire::ItemId;

use crate::adding::NewItem;

#[derive(Debug, Default)]
pub struct Replay {
    spaces: Vec<(Pid, Option<lince_scene::Text>)>,
    pub placed: Vec<(NewItem, u8, ItemId)>,
    pub removed: Vec<ItemId>,
    pub later: usize,
    pub shown: bool,
    pub workspaces: Vec<u8>,
}

fn items_by_pid<H: Host>(stage: &Stage<H>) -> HashMap<Pid, ItemId> {
    let pl = &stage.shell().placements;
    (0..pl.len() as usize)
        .filter_map(|row| match pl.content[row] {
            ContentRef::Native(item) => stage.item_pid(item).map(|pid| (pid, item)),
            _ => None,
        })
        .collect()
}

pub fn replay<H: Host>(
    stage: &mut Stage<H>,
    stage_of: &dyn Fn(Pid) -> Option<u8>,
    ops: &[SceneOp],
) -> Replay {
    use lince_stage::shell::undo::ReplaySkip;
    let first = stage.replay(ops);
    let mut out = Replay {
        spaces: ops.iter().filter_map(|op| match op {
            SceneOp::Setting {pid,key,value} if &**key == nucleus::canvas::declaration::space::KEY =>
                Some((*pid, match value {Some(lince_scene::Value::Text(raw))=>Some(raw.clone()), _=>None})),
            _ => None,
        }).collect(),
        shown: first.shown,
        workspaces: first.workspaces.clone(),
        ..Replay::default()
    };
    let mut again: Vec<SceneOp> = Vec::new();
    for (i, skip) in first.skipped {
        match (skip, &ops[i]) {
            (ReplaySkip::UnknownPid(_), op) => again.push(op.clone()),
            (ReplaySkip::NotOnStage, SceneOp::AddPlacement(np)) => {
                let Some(canvas) = stage_of(np.placement.workspace) else {
                    out.later += 1;
                    continue;
                };
                let known = items_by_pid(stage);
                let n = NewItem {
                    placement: np.placement.clone(),
                    area: np.area.clone(),
                    settings: np.settings.clone(),
                };
                match crate::adding::place_with(
                    stage,
                    canvas,
                    [0.0, 0.0],
                    std::slice::from_ref(&n),
                    false,
                    &known,
                )
                .first()
                {
                    Some(Some(item)) => {
                        if np.at != ZAt::Top {
                            again.push(SceneOp::Stack {
                                pid: np.placement.pid,
                                workspace: np.placement.workspace,
                                at: np.at.clone(),
                            });
                        }
                        out.placed.push((n, canvas, *item));
                        if !out.workspaces.contains(&canvas) {
                            out.workspaces.push(canvas);
                        }
                    }
                    _ => out.later += 1,
                }
            }
            (ReplaySkip::NotOnStage, SceneOp::RemovePlacement(pid)) => {
                out.removed.extend(stage.remove_unsaved(&[*pid]))
            }
            _ => out.later += 1,
        }
    }
    if !again.is_empty() {
        let second = stage.replay(&again);
        out.later += second.skipped.len();
        out.shown |= second.shown;
        for w in second.workspaces {
            if !out.workspaces.contains(&w) {
                out.workspaces.push(w);
            }
        }
    }
    out.shown |= !out.placed.is_empty() || !out.removed.is_empty();
    out
}

pub fn notices(
    undone: Option<(&str, usize)>,
    redo: bool,
    hidden: &[String],
    later: usize,
) -> Vec<(String, bool)> {
    let verb = if redo { "redo" } else { "undo" };
    let Some((label, conflicts)) = undone else {
        return vec![(format!("Nothing to {verb}."), false)];
    };
    let mut out = Vec::new();
    if conflicts > 0 {
        let what = if conflicts == 1 {
            "1 change was".to_string()
        } else {
            format!("{conflicts} changes were")
        };
        out.push((
            format!(
                "{what} not {}: they changed since.",
                if redo { "redone" } else { "undone" }
            ),
            false,
        ));
    }
    match hidden {
        [] => {}
        [one] => out.push((
            format!(
                "{} {label} in workspace '{one}'.",
                if redo { "Redid" } else { "Undid" }
            ),
            true,
        )),
        many => out.push((
            format!(
                "{} {label} in {} workspaces not shown.",
                if redo { "Redid" } else { "Undid" },
                many.len()
            ),
            true,
        )),
    }
    if later > 0 {
        out.push((
            format!("Part of the {verb} shows after Lince starts again."),
            false,
        ));
    }
    out
}

fn say(w: &mut World, lines: Vec<(String, bool)>, show: Option<u8>) {
    for (line, names_where) in lines {
        match show.filter(|_| names_where) {
            Some(stage) => crate::notice::offer(
                w,
                std::sync::Arc::from(line),
                "Show",
                std::rc::Rc::new(move |w: &mut World| crate::workspace::show_stage(w, stage)),
            ),
            None => w.notices.push(std::sync::Arc::from(line)),
        }
    }
}

pub fn apply(w: &mut World, undone: Option<(Replay, std::sync::Arc<str>, usize)>, redo: bool) {
    let Some((replay, label, conflicts)) = undone else {
        say(w, notices(None, redo, &[], 0), None);
        return;
    };
    for (pid, raw) in &replay.spaces {
        crate::workspace::space::restore(w,*pid,raw.clone());
    }
    for (n, ws, item) in &replay.placed {
        crate::store::declare_in(w, *item, n, Some(*ws));
    }
    if !replay.removed.is_empty() {
        w.remove(&replay.removed);
        crate::store::forget(w, &replay.removed);
    }
    let hidden = if replay.shown {
        Vec::new()
    } else {
        crate::workspace::names_of(w, &replay.workspaces)
    };
    let show = if replay.shown {
        None
    } else {
        replay.workspaces.first().copied()
    };
    say(
        w,
        notices(Some((&label, conflicts)), redo, &hidden, replay.later),
        show,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notices_say_what_the_user_does_not_see() {
        let lines =
            |n: Vec<(String, bool)>| n.into_iter().map(|(line, _)| line).collect::<Vec<_>>();
        assert_eq!(lines(notices(None, false, &[], 0)), ["Nothing to undo."]);
        assert_eq!(lines(notices(None, true, &[], 0)), ["Nothing to redo."]);
        assert!(
            notices(Some(("move of 'Kanban'", 0)), false, &[], 0).is_empty(),
            "an undo the user sees says nothing"
        );
        let hidden = notices(
            Some(("move of 'Kanban'", 2)),
            false,
            &["Daily".to_string()],
            1,
        );
        assert_eq!(
            hidden
                .iter()
                .map(|(_, names_where)| *names_where)
                .collect::<Vec<_>>(),
            [false, true, false],
            "only the line that names the workspace offers Show"
        );
        assert_eq!(
            lines(hidden),
            [
                "2 changes were not undone: they changed since.",
                "Undid move of 'Kanban' in workspace 'Daily'.",
                "Part of the undo shows after Lince starts again."
            ]
        );
        assert_eq!(
            lines(notices(
                Some(("removal of 3 items", 1)),
                true,
                &["A".to_string(), "B".to_string()],
                1
            )),
            [
                "1 change was not redone: they changed since.",
                "Redid removal of 3 items in 2 workspaces not shown.",
                "Part of the redo shows after Lince starts again."
            ]
        );
    }

    #[test]
    fn an_addition_and_a_removal_are_replayed_in_shells_order() {
        use lince_scene::{Content, NewPlacement, Placement, PlacementValue, WorldPos, ZAt};
        use lince_stage::harness::{NullStageConfig, spawn_null};
        let (stage_ends, _content, dynamics) = lince_wire::channels().expect("rings");
        std::mem::forget(dynamics);
        let (ws, pid) = (Pid::generate(), Pid::generate());
        let placement = Placement::new(
            pid,
            ws,
            Content::Native {
                kind: "notes".into(),
            },
            WorldPos::from_units([100.0, 50.0, 0.0]),
            [200.0, 100.0],
        );
        let (stage, _grants, (removed, gone, placed, later, saved_again)) =
            spawn_null(NullStageConfig::default(), stage_ends, move |s| {
                let a = s.add_workspace();
                let n = NewItem {
                    placement: placement.clone(),
                    area: None,
                    settings: Vec::new(),
                };
                let item =
                    crate::adding::place_in(s, a, [0.0, 0.0], std::slice::from_ref(&n), false)[0]
                        .expect("placed");
                let stage_of = move |_: Pid| Some(a);
                let undone_addition = replay(s, &stage_of, &[SceneOp::RemovePlacement(pid)]);
                let gone = !items_by_pid(s).contains_key(&pid);
                let undone_removal = replay(
                    s,
                    &stage_of,
                    &[
                        SceneOp::SetPlacement {
                            pid,
                            value: PlacementValue::Pos(WorldPos::from_units([400.0, 300.0, 0.0])),
                        },
                        SceneOp::AddPlacement(Box::new(NewPlacement {
                            placement: placement.clone(),
                            at: ZAt::Top,
                            area: None,
                            settings: Vec::new(),
                        })),
                    ],
                );
                let again = undone_removal.placed.first().map(|(_, _, i)| *i);
                (
                    undone_addition.removed == [item],
                    gone,
                    undone_removal.placed.len(),
                    undone_removal.later,
                    again.and_then(|i| s.item_pid(i)),
                )
            })
            .expect("the null host starts");
        stage.stop().expect("a clean stop");
        assert!(removed, "the item comes back for Content to remove");
        assert!(gone, "the Stage holds the placement no more");
        assert_eq!(
            (placed, later),
            (1, 0),
            "placed again, and the move before it applied once it was"
        );
        assert_eq!(saved_again, Some(pid), "with its own id");
    }
}

#[cfg(test)]
mod content_tests {
    use super::*;

    #[test]
    fn content_removes_an_undone_addition_and_says_when_there_was_nothing() {
        use lince_content::harness::{StageDouble, headless_content};
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().expect("fonts"))
            .expect("content");
        let mut d = StageDouble::new(c, block, [800.0, 480.0]);
        d.w()
            .add_item(1, "Card", std::rc::Rc::new(|_: &mut World, _, _| {}));
        d.w().items.get_mut(&1).expect("the card").record = Some(7);
        apply(
            d.w(),
            Some((
                Replay {
                    removed: vec![1],
                    shown: true,
                    ..Replay::default()
                },
                std::sync::Arc::from("addition of 'Card'"),
                0,
            )),
            false,
        );
        assert!(!d.w().items.contains_key(&1), "the item went");
        assert!(d.w().notices.is_empty(), "shown: nothing to say");
        apply(d.w(), None, true);
        assert_eq!(
            d.w().notices.last().map(|n| n.to_string()),
            Some("Nothing to redo.".to_string())
        );
    }
}
