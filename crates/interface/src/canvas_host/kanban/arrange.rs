//! A store board's columns laid side by side again, and the board's data source switched, on the
//! scene worker: both read the saved scene and change it as one undo group.
//!
//! - **Arrange** (the old board's `arrange` at `51684cbe`, run whenever a column changed): the
//!   columns stand side by side from the first column's left edge, each at the first's height;
//!   each header Sand is centred over its column (as wide, its bottom on the column's top); the
//!   source Area holds them all, the headers' band included. The Program asks after a column's
//!   width changes (a resize from either edge).
//! - **Source** (the old Area panel's "Data source", Local or Organ): the board's Protein reads
//!   this Cell's Records or another Organ's. The eight Areas are declared for that Organ, as a
//!   board authored for it on the Canvas is: the source Area's Protein names the Organ, every Area
//!   and the board's item carry it, and each is declared again.
use super::*;
use lince_content::{
    jobs::Poster,
    reactive::{RtExt, Signal},
    world::World,
};

pub(crate) enum Op {
    Arrange,
    /// `None`: this Cell; `Some(uid)`: the Organ Record `uid` (empty while none is chosen).
    Source(Option<String>),
}
pub(crate) struct Request {
    board: Pid,
    op: Op,
    poster: Poster,
    status: Option<Signal<Arc<str>>>,
}

struct Service(tokio::sync::mpsc::Sender<topology::Job>);
pub(in crate::canvas_host) fn install(w: &mut World, tx: tokio::sync::mpsc::Sender<topology::Job>) {
    w.set_ext(std::rc::Rc::new(Service(tx)));
}

/// Asks the scene worker to carry `op` out on board `board` (its item's persistent id); what goes
/// wrong is written to `status`, when given.
pub(crate) fn send(w: &mut World, board: Pid, op: Op, status: Option<Signal<Arc<str>>>) {
    let Some(service) = w.ext::<Service>() else {
        return;
    };
    let req = Request {
        board,
        op,
        poster: w.poster(),
        status,
    };
    if service.0.try_send(topology::Job::Kanban(req)).is_err()
        && let Some(s) = status
    {
        w.set(s, Arc::from("The scene worker is unavailable."));
    }
}

pub(in crate::canvas_host) fn handle(host: &mut Host, req: Request) {
    let result: Result<(),String> = (|| {
        let (_, version, scene) = host.read()?;
        let (ops, refresh) = plan(&scene,req.board,&req.op)?;
        if ops.is_empty() {
            return Ok(());
        }
        host.commit(version, ops, refresh, &scene, Box::new(|| true))?;
        Ok(())
    })();
    if let (Err(e), Some(status)) = (result, req.status) {
        req.poster.post(move |w| {
            if w.rt.signal_alive(status.id) {
                w.set(status, Arc::from(e));
            }
        });
    }
}

pub(in crate::canvas_host) fn plan(
    scene:&Scene, id:Pid, op:&Op,
) -> Result<(Vec<SceneOp>,Vec<NewItem>),String> {
    let board=scene.placements.get(&id).ok_or("This Kanban is closed.")?;
    if snapshot::protected(scene,board) {
        return Err("This Kanban cannot be changed here.".into());
    }
    match op {
        Op::Arrange => Ok((arrange(scene,id),Vec::new())),
        Op::Source(organ) => source(scene,id,organ.as_deref()),
    }
}

/// The header Sands of board `host` by the column they head: the board's own item heads the first
/// when its headers are items of their own.
fn headers(s: &Scene, host: Pid) -> BTreeMap<usize, Pid> {
    let mut out: BTreeMap<usize, Pid> = header_items(s, host)
        .into_iter()
        .filter_map(|pid| match s.settings.get(&(pid, HEADER_SLOT.into())) {
            Some(Value::Int(slot)) => Some((usize::try_from(*slot).ok()?, pid)),
            _ => None,
        })
        .collect();
    if s.settings.get(&(host, HEADER_ITEMS.into())) == Some(&Value::Bool(true)) {
        out.insert(1, host);
    }
    out
}

/// The moves and resizes that lay board `host` out as the old board did; none for a board whose
/// parts stand in 3D, are pinned or turned (its own pose is kept there).
fn arrange(s: &Scene, host: Pid) -> Vec<SceneOp> {
    let parts = children(s, host);
    let flat = |p: &Placement| {
        p.pin.is_none()
            && p.room.is_none()
            && p.orientation.is_none_or(|o| o == lince_scene::IDENTITY)
            && p.pos.to_units()[2] == 0.
    };
    let columns: Vec<&Placement> = (1..8)
        .filter_map(|slot| s.placements.get(parts.get(&slot)?))
        .collect();
    let Some(first) = columns.first().copied() else {
        return Vec::new();
    };
    if !columns.iter().all(|p| flat(p)) {
        return Vec::new();
    }
    let mut ops = Vec::new();
    let mut place = |p: &Placement, at: [f64; 2], size: [f32; 2]| {
        let now = p.pos.to_units();
        if (now[0] - at[0]).abs() > 0.5 || (now[1] - at[1]).abs() > 0.5 {
            ops.push(SceneOp::SetPlacement {
                pid: p.pid,
                value: PlacementValue::Pos(WorldPos::from_units([at[0], at[1], now[2]])),
            });
        }
        if (p.natural[0] - size[0]).abs() > 0.5 || (p.natural[1] - size[1]).abs() > 0.5 {
            ops.push(SceneOp::SetPlacement {
                pid: p.pid,
                value: PlacementValue::Natural(size),
            });
        }
    };
    let [fx, fy, _] = first.pos.to_units();
    let mut left = fx - f64::from(first.natural[0]) * 0.5;
    let (mut bottom, mut top) = (0f64, 0f64);
    let heads = headers(s, host);
    for (slot, column) in
        (1..8).filter_map(|slot| Some((slot, s.placements.get(parts.get(&slot)?)?)))
    {
        let [w, h] = column.natural.map(f64::from);
        let centre = [left + w * 0.5, fy];
        place(column, centre, column.natural);
        if let Some(header) = heads
            .get(&slot)
            .and_then(|pid| s.placements.get(pid))
            .filter(|p| p.pin.is_none())
        {
            let height = header.natural[1];
            place(
                header,
                [centre[0], fy - h * 0.5 - f64::from(height) * 0.5],
                [column.natural[0], height],
            );
        }
        left += w;
        bottom = bottom.max(h * 0.5);
        top = top.max(h * 0.5 + f64::from(HEADER));
    }
    if let Some(source) = parts
        .get(&0)
        .and_then(|pid| s.placements.get(pid))
        .filter(|p| flat(p) && p.group.is_some() && p.group == first.group)
    {
        let width = left - (fx - f64::from(first.natural[0]) * 0.5);
        let x = fx - f64::from(first.natural[0]) * 0.5 + width * 0.5;
        place(
            source,
            [x, fy + (bottom - top) * 0.5],
            [width as f32, (bottom + top) as f32],
        );
    }
    ops
}

/// Board `host` switched to `organ` (`None`: this Cell): the settings that declare its Areas for
/// it, and the items declared again with them.
fn source(
    s: &Scene,
    host: Pid,
    organ: Option<&str>,
) -> Result<(Vec<SceneOp>, Vec<NewItem>), String> {
    if organ.is_some_and(|o| o.len() > 128 || o.chars().any(char::is_control)) {
        return Err("Choose a known Organ UID.".into());
    }
    let parts = children(s, host);
    let source_pid = *parts.get(&0).ok_or("The board's source Area is missing.")?;
    let value = |cfg: &mut Json| {
        cfg["source"] = organ.map_or(json!("Local"), |o| json!({"Organ":o}));
        cfg["enabled"] = json!(true);
    };
    let mut ops = Vec::new();
    let raw = setting(s, source_pid, SOURCE).ok_or("The board's source Area is not a Kanban's.")?;
    let mut region: Region = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let mut cfg = region::config(&region)?;
    value(&mut cfg["protein"]);
    region
        .settings
        .insert("configuration".into(), json!(cfg.to_string()));
    ops.push(SceneOp::Setting {
        pid: source_pid,
        key: SOURCE.into(),
        value: Some(Value::Text(
            serde_json::to_string(&region)
                .map_err(|e| e.to_string())?
                .into(),
        )),
    });
    if let Some(raw) = setting(s, host, STATE) {
        let mut blueprint = read(raw, host)?;
        if let Some(r) = blueprint
            .areas
            .iter_mut()
            .find(|r| r.id == blueprint.board.source)
        {
            let mut cfg = region::config(r)?;
            value(&mut cfg["protein"]);
            r.settings
                .insert("configuration".into(), json!(cfg.to_string()));
        }
        ops.push(SceneOp::Setting {
            pid: host,
            key: STATE.into(),
            value: Some(Value::Text(
                serde_json::to_string(&blueprint)
                    .map_err(|e| e.to_string())?
                    .into(),
            )),
        });
    }
    let remote = organ.map(|o| Value::Text(o.into()));
    ops.push(SceneOp::Setting {
        pid: host,
        key: REMOTE.into(),
        value: Some(remote.clone().unwrap_or(Value::Bool(false))),
    });
    for pid in parts.values() {
        ops.push(SceneOp::Setting {
            pid: *pid,
            key: REMOTE.into(),
            value: remote.clone(),
        });
    }
    let mut trial = s.clone();
    for op in &ops {
        trial.apply(op).map_err(|e| e.to_string())?;
    }
    let refresh = parts
        .values()
        .copied()
        .chain(std::iter::once(host))
        .filter_map(|pid| super::super::saved(&trial, pid))
        .collect();
    Ok((ops, refresh))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::{NewWorkspace, Workspace, ZAt};

    /// A store board saved in a fresh scene: its host, then its parts by slot.
    fn board() -> (Scene, Pid, BTreeMap<usize, Pid>, BTreeMap<usize, Pid>) {
        let mut s = Scene::new();
        let ws = Pid::generate();
        s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(ws, "Canvas", 0),
            settings: Vec::new(),
        })))
        .expect("a workspace");
        let (items, group) = store_board();
        s.apply(&SceneOp::AddGroup {
            group: Box::new(group),
            settings: Vec::new(),
        })
        .expect("the group");
        let mut host = Pid::NIL;
        for mut n in items {
            n.placement.workspace = ws;
            if matches!(&n.placement.content,Content::Native{kind} if kind.as_ref()=="kanban") {
                host = n.placement.pid;
            }
            s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: n.placement,
                area: n.area,
                settings: n.settings,
                at: ZAt::Top,
            })))
            .expect("a part");
        }
        let (parts, heads) = (children(&s, host), headers(&s, host));
        (s, host, parts, heads)
    }

    fn apply(s: &mut Scene, ops: &[SceneOp]) {
        for op in ops {
            s.apply(op).expect("applied");
        }
    }

    /// A board as the store places it is laid out already: nothing to do.
    #[test]
    fn a_fresh_board_is_left_as_it_is() {
        let (s, host, parts, heads) = board();
        assert_eq!((parts.len(), heads.len()), (8, 7));
        assert!(arrange(&s, host).is_empty());
    }

    /// The third column widened by 100 from its left edge: it stands right of the second again,
    /// the columns after it move 100 to the right, its header is centred over it and as wide, and
    /// the source Area holds the wider board.
    #[test]
    fn a_column_resized_from_its_left_edge_is_laid_back_beside_the_others() {
        let (mut s, host, parts, heads) = board();
        let at = |s: &Scene, pid: &Pid| s.placements[pid].pos.to_units();
        let before: BTreeMap<usize, [f64; 3]> =
            parts.iter().map(|(k, p)| (*k, at(&s, p))).collect();
        let third = parts[&3];
        let [x, y, z] = before[&3];
        apply(
            &mut s,
            &[
                SceneOp::SetPlacement {
                    pid: third,
                    value: PlacementValue::Natural([COLUMN[0] + 100., COLUMN[1]]),
                },
                SceneOp::SetPlacement {
                    pid: third,
                    value: PlacementValue::Pos(WorldPos::from_units([x - 50., y, z])),
                },
            ],
        );
        let ops = arrange(&s, host);
        apply(&mut s, &ops);
        for slot in 1..8 {
            let shift = match slot {
                1 | 2 => 0.,
                3 => 50.,
                _ => 100.,
            };
            assert!(
                (at(&s, &parts[&slot])[0] - (before[&slot][0] + shift)).abs() < 1e-6,
                "column {slot}"
            );
        }
        let header = &s.placements[&heads[&3]];
        assert!((header.pos.to_units()[0] - (before[&3][0] + 50.)).abs() < 1e-6);
        assert_eq!(header.natural[0], COLUMN[0] + 100.);
        let source = &s.placements[&parts[&0]];
        assert_eq!(source.natural, [COLUMN[0] * 7. + 100., COLUMN[1] + HEADER]);
        assert!(arrange(&s, host).is_empty(), "laid out once");
    }

    /// Switching a board to another Organ declares each Area and the board's item for it, and back.
    #[test]
    fn a_board_switched_to_an_organ_declares_its_areas_for_it() {
        let (mut s, host, parts, _) = board();
        let (ops, refresh) = source(&s, host, Some("r_organ")).expect("switched");
        apply(&mut s, &ops);
        assert_eq!(refresh.len(), 9);
        for pid in parts.values().chain(std::iter::once(&host)) {
            assert_eq!(
                s.settings.get(&(*pid, REMOTE.into())),
                Some(&Value::Text("r_organ".into()))
            );
        }
        let n = super::super::super::saved(&s, host).expect("the board");
        assert_eq!(remote::board_source(&n).as_deref(), Some("r_organ"));
        let (ops, _) = source(&s, host, None).expect("back");
        apply(&mut s, &ops);
        let n = super::super::super::saved(&s, host).expect("the board");
        assert_eq!(remote::board_source(&n), None);
        assert!(
            parts
                .values()
                .all(|pid| !s.settings.contains_key(&(*pid, REMOTE.into())))
        );
    }
}
