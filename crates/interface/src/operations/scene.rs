use std::collections::BTreeMap;
use std::path::Path;

use lince_journal::model::{Edit, Kind, ModelStore, Overlay, Refusal};
use lince_scene::doc::{
    self, Coordinate, Decimal, Definition, DefinitionKind, DocOp, Document, Placement, Pose,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::calendar::Calendar;
use super::plan::b14;

pub const TITLE: &str = "Shed on the plot";
pub const PLANNER: &str = "planner";
pub const VISITOR: &str = "visitor";
pub const KEPT_PART: &str = "Shed foundation";

const PARTS: [(&str, [i128; 3], u32); 5] = [
    ("Shed foundation", [0, 0, 0], 7),
    ("Shed floor", [0, 3, 0], 7),
    ("Shed wall north", [0, 15, -15], 9),
    ("Shed wall south", [0, 15, 15], 9),
    ("Shed roof", [0, 30, 0], 11),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Style {
    Ghost,
    Moved,
    Removed,
    Accepted,
}

impl Style {
    fn word(self) -> &'static str {
        match self {
            Style::Ghost => "Ghost",
            Style::Moved => "Moved",
            Style::Removed => "Removed",
            Style::Accepted => "Accepted",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub style: Style,
    pub name: String,
    pub at: [f64; 3],
    pub from: Option<[f64; 3]>,
}

fn number(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

fn metres(p: [f64; 3]) -> String {
    format!("({}, {}, {}) m", number(p[0]), number(p[1]), number(p[2]))
}

impl Shown {
    pub fn line(&self) -> String {
        match self.from {
            Some(from) => format!(
                "{} · {} from {} to {}",
                self.style.word(),
                self.name,
                metres(from),
                metres(self.at)
            ),
            None => format!(
                "{} · {} at {}",
                self.style.word(),
                self.name,
                metres(self.at)
            ),
        }
    }
}

fn pose(dm: [i128; 3]) -> Pose {
    Pose::at(dm.map(|v| {
        Coordinate::typed(Decimal {
            mantissa: v,
            scale: 1,
        })
    }))
}

fn define(doc: &mut Document, name: &str) -> RevisionId {
    let key = RevisionId::generate();
    doc.definitions.insert(
        key,
        Definition {
            part: ObjectId::generate(),
            name: Text::from(name),
            kind: DefinitionKind::Part,
            source: None,
            requires: Vec::new(),
            local_only: false,
            slots: BTreeMap::new(),
        },
    );
    key
}

fn name_of(d: &Document, p: &Placement) -> String {
    d.definitions
        .get(&p.definition)
        .map_or_else(|| "?".to_string(), |def| def.name.to_string())
}

pub struct ScenarioScene {
    store: ModelStore,
    scenario: Overlay,
    days: Vec<u32>,
    calendar: Calendar,
    granted: Vec<String>,
    planner: Pid,
    refusal: String,
}

impl ScenarioScene {
    pub fn plan(dir: &Path) -> Result<ScenarioScene, String> {
        let mut doc = Document::new();
        let plot = define(&mut doc, "Plot");
        let tank = define(&mut doc, "Water tank");
        let fence = define(&mut doc, "Old fence");
        let parts: Vec<RevisionId> = PARTS
            .iter()
            .map(|(name, _, _)| define(&mut doc, name))
            .collect();
        let (tank_slot, fence_slot) = (SlotId::generate(), SlotId::generate());
        let tank_at = pose([60, 0, 20]);
        let fence_placement = Placement::new(fence, pose([-40, 0, 0]));
        doc.placements
            .insert(SlotId::generate(), Placement::new(plot, pose([0, 0, 0])));
        doc.placements
            .insert(tank_slot, Placement::new(tank, tank_at));
        doc.placements.insert(fence_slot, fence_placement.clone());
        let mut store = ModelStore::create_dir(dir, doc).map_err(|e| e.to_string())?;
        let planner = Pid::generate();
        let edit = |request: &str, ops: Vec<DocOp>| Edit {
            request: Text::from(request),
            actor: Some(planner),
            ops,
        };
        let mut queued = vec![
            (
                edit(
                    "b56-remove-old-fence",
                    vec![DocOp::Remove {
                        slot: fence_slot,
                        was: fence_placement,
                    }],
                ),
                7,
            ),
            (
                edit(
                    "b56-move-water-tank",
                    vec![DocOp::Move {
                        slot: tank_slot,
                        from: tank_at,
                        to: pose([60, 0, 60]),
                    }],
                ),
                7,
            ),
        ];
        let mut first_ghost = None;
        for ((name, at, day), key) in PARTS.iter().zip(&parts) {
            let slot = SlotId::generate();
            if first_ghost.is_none() {
                first_ghost = Some((slot, pose(*at)));
            }
            let request = format!("b56-place-{}", name.to_lowercase().replace(' ', "-"));
            queued.push((
                edit(
                    request.as_str(),
                    vec![DocOp::Place {
                        slot,
                        placement: Placement::new(*key, pose(*at)),
                    }],
                ),
                *day,
            ));
        }
        let mut scenario = Overlay::hold(&store, Kind::Scenario, Some(planner));
        let mut days = Vec::new();
        for (e, day) in queued {
            scenario.push(e).map_err(|e| e.to_string())?;
            days.push(day);
        }
        let refusal = match first_ghost {
            None => "The scenario places nothing".to_string(),
            Some((slot, at)) => {
                let attempt = Edit {
                    request: Text::from("b56-accepted-edit-of-a-ghost"),
                    actor: None,
                    ops: vec![DocOp::Move {
                        slot,
                        from: at,
                        to: pose([10, 0, 0]),
                    }],
                };
                match store.accept(&attempt) {
                    Err(Refusal::Op { .. }) => "An accepted edit naming a ghost is refused: it \
                                                is not in the accepted scene"
                        .to_string(),
                    Err(other) => format!("An accepted edit naming a ghost is refused: {other}"),
                    Ok(_) => "An accepted edit naming a ghost was accepted".to_string(),
                }
            }
        };
        Ok(ScenarioScene {
            store,
            scenario,
            days,
            calendar: b14().calendar,
            granted: vec![PLANNER.to_string()],
            planner,
            refusal,
        })
    }

    fn granted(&self, principal: &str) -> bool {
        self.granted.iter().any(|g| g == principal)
    }

    pub fn dates(&self) -> Vec<u32> {
        let mut d = self.days.clone();
        d.sort_unstable();
        d.dedup();
        d
    }

    pub fn view(&self, principal: &str, position: usize) -> Result<Vec<Shown>, String> {
        let accepted = self.store.document();
        let mut rows = Vec::new();
        if !self.granted(principal) {
            for p in accepted.placements.values() {
                rows.push(Shown {
                    style: Style::Accepted,
                    name: name_of(accepted, p),
                    at: p.pose.metres(),
                    from: None,
                });
            }
        } else {
            let dates = self.dates();
            let until = position
                .min(dates.len())
                .checked_sub(1)
                .and_then(|i| dates.get(i).copied());
            let mut then = accepted.clone();
            for (queued, day) in self.scenario.queue().iter().zip(&self.days) {
                if until.is_some_and(|u| *day <= u) {
                    doc::apply_all(&mut then, &queued.edit.ops)
                        .map_err(|(_, e)| format!("{}: {e}", queued.edit.request))?;
                }
            }
            for (slot, p) in &accepted.placements {
                let (style, at, from) = match then.placements.get(slot) {
                    None => (Style::Removed, p.pose, None),
                    Some(q) if q.pose != p.pose => (Style::Moved, q.pose, Some(p.pose.metres())),
                    Some(_) => (Style::Accepted, p.pose, None),
                };
                rows.push(Shown {
                    style,
                    name: name_of(accepted, p),
                    at: at.metres(),
                    from,
                });
            }
            for (slot, q) in &then.placements {
                if !accepted.placements.contains_key(slot) {
                    rows.push(Shown {
                        style: Style::Ghost,
                        name: name_of(&then, q),
                        at: q.pose.metres(),
                        from: None,
                    });
                }
            }
        }
        rows.sort_by(|a, b| a.style.cmp(&b.style).then_with(|| a.name.cmp(&b.name)));
        Ok(rows)
    }

    pub fn lines(&self, principal: &str, position: usize) -> Result<(String, Vec<String>), String> {
        let dates = self.dates();
        let position = position.min(dates.len());
        let rows = self.view(principal, position)?;
        let day = position
            .checked_sub(1)
            .and_then(|i| dates.get(i).copied())
            .unwrap_or(0);
        let when = self.calendar.date(day);
        let count = |s: Style| rows.iter().filter(|r| r.style == s).count();
        let mut out = Vec::new();
        if !self.granted(principal) {
            out.push(format!(
                "Accepted scene · seen by the {principal} · no scenario granted"
            ));
            out.extend(rows.iter().map(Shown::line));
            let status = format!(
                "The {principal} sees no scenario: {} accepted occurrences",
                rows.len()
            );
            return Ok((status, out));
        }
        out.push(format!(
            "{TITLE} · seen by the {principal} · {when} · date {position} of {}",
            dates.len()
        ));
        let accepted = &self.store.document().placements;
        let only: Vec<&Placement> = self
            .scenario
            .document()
            .placements
            .iter()
            .filter(|(slot, _)| !accepted.contains_key(*slot))
            .map(|(_, p)| p)
            .collect();
        out.push(format!(
            "Scenario occurrences carrying no Record: {} of {}",
            only.iter().filter(|p| p.record.is_none()).count(),
            only.len()
        ));
        out.push(self.refusal.clone());
        out.push(format!(
            "Accepted scene · receipts {} · revision {}",
            self.store.receipts().count(),
            self.store.revision().short()
        ));
        out.extend(rows.iter().map(Shown::line));
        let status = format!(
            "Scenario time {when}: {} ghosted, {} moved, {} removed beside {} accepted",
            count(Style::Ghost),
            count(Style::Moved),
            count(Style::Removed),
            count(Style::Accepted)
        );
        Ok((status, out))
    }

    pub fn keep(&mut self, part: &str) -> Result<String, String> {
        let planned = self.scenario.document();
        let at = self
            .scenario
            .queue()
            .iter()
            .position(|q| {
                q.edit.ops.iter().any(|op| match op {
                    DocOp::Place { placement, .. } => planned
                        .definitions
                        .get(&placement.definition)
                        .is_some_and(|d| &*d.name == part),
                    _ => false,
                })
            })
            .ok_or_else(|| format!("{TITLE} plans no {part}"))?;
        let edit = self
            .scenario
            .queue()
            .get(at)
            .map(|q| q.edit.clone())
            .ok_or("no such edit")?;
        let rest: Vec<(Edit, u32)> = self
            .scenario
            .queue()
            .iter()
            .zip(&self.days)
            .enumerate()
            .filter(|(i, _)| *i != at)
            .map(|(_, (q, day))| (q.edit.clone(), *day))
            .collect();
        let mut proposal = Overlay::hold(&self.store, Kind::Draft, Some(self.planner));
        proposal.push(edit).map_err(|e| e.to_string())?;
        let published = proposal
            .publish(&mut self.store)
            .map_err(|e| e.to_string())?;
        let receipt = match (published.accepted.as_slice(), published.kept.len()) {
            ([receipt], 0) => receipt.clone(),
            _ => {
                return Err(format!(
                    "Keeping {part} gave {} receipts and {} conflicts",
                    published.accepted.len(),
                    published.kept.len()
                ));
            }
        };
        self.scenario = Overlay::hold(&self.store, Kind::Scenario, Some(self.planner));
        self.days.clear();
        for (e, day) in rest {
            self.scenario.push(e).map_err(|e| e.to_string())?;
            self.days.push(day);
        }
        Ok(format!(
            "Kept {part}: 1 proposal, 1 receipt ({}); now an ordinary occurrence",
            receipt.request
        ))
    }

    pub fn discard(&mut self) -> String {
        let before = self.store.revision();
        let dropped = self.scenario.queue().len();
        self.scenario.discard(&self.store);
        self.days.clear();
        let after = self.store.revision();
        let same = if before == after {
            "equal"
        } else {
            "different"
        };
        format!(
            "Discarded the rest of {TITLE}: {dropped} scenario edits dropped; the accepted \
             revision is {same} before and after · {}",
            after.short()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ghosts(s: &ScenarioScene, position: usize) -> usize {
        s.view(PLANNER, position)
            .unwrap()
            .iter()
            .filter(|r| r.style == Style::Ghost)
            .count()
    }

    #[test]
    fn the_parts_appear_ghosted_on_their_delivery_dates() {
        let dir = tempfile::tempdir().unwrap();
        let s = ScenarioScene::plan(&dir.path().join("b56")).unwrap();
        assert_eq!(s.dates(), vec![7, 9, 11]);
        assert_eq!(
            (ghosts(&s, 0), ghosts(&s, 1), ghosts(&s, 2), ghosts(&s, 3)),
            (0, 2, 4, 5)
        );
        let lines: Vec<String> = s
            .view(PLANNER, 1)
            .unwrap()
            .iter()
            .map(Shown::line)
            .collect();
        assert_eq!(
            lines,
            vec![
                "Ghost · Shed floor at (0, 0.3, 0) m",
                "Ghost · Shed foundation at (0, 0, 0) m",
                "Moved · Water tank from (6, 0, 2) m to (6, 0, 6) m",
                "Removed · Old fence at (-4, 0, 0) m",
                "Accepted · Plot at (0, 0, 0) m",
            ]
        );
        let (status, _) = s.lines(PLANNER, 3).unwrap();
        assert_eq!(
            status,
            "Scenario time Fri 18 Dec: 5 ghosted, 1 moved, 1 removed beside 1 accepted"
        );
        assert!(
            s.refusal
                .starts_with("An accepted edit naming a ghost is refused"),
            "{}",
            s.refusal
        );
        assert_eq!(s.store.receipts().count(), 0);
    }

    #[test]
    fn a_visitor_without_a_grant_sees_no_scenario() {
        let dir = tempfile::tempdir().unwrap();
        let s = ScenarioScene::plan(&dir.path().join("b56")).unwrap();
        let seen = s.view(VISITOR, 3).unwrap();
        assert_eq!(seen.len(), 3);
        assert!(seen.iter().all(|r| r.style == Style::Accepted));
        let (status, lines) = s.lines(VISITOR, 3).unwrap();
        assert_eq!(
            status,
            "The visitor sees no scenario: 3 accepted occurrences"
        );
        assert!(!lines.iter().any(|l| l.contains(TITLE)));
        assert!(!lines.iter().any(|l| l.contains("Shed")));
        assert!(
            !lines
                .iter()
                .any(|l| l.starts_with("Ghost") || l.starts_with("Moved"))
        );
    }

    #[test]
    fn discarding_leaves_the_accepted_revision_equal() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = ScenarioScene::plan(&dir.path().join("b56")).unwrap();
        let before = s.store.revision();
        let said = s.discard();
        assert_eq!(s.store.revision(), before);
        assert!(s.scenario.is_empty());
        assert!(said.contains("7 scenario edits dropped; the accepted revision is equal"));
        assert_eq!(ghosts(&s, 3), 0);
    }

    #[test]
    fn keeping_one_part_gives_one_receipt_and_an_ordinary_occurrence() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = ScenarioScene::plan(&dir.path().join("b56")).unwrap();
        let before = s.store.revision();
        let said = s.keep(KEPT_PART).unwrap();
        assert_eq!(
            said,
            "Kept Shed foundation: 1 proposal, 1 receipt (b56-place-shed-foundation); now an \
             ordinary occurrence"
        );
        assert_eq!(s.store.receipts().count(), 1);
        assert_ne!(s.store.revision(), before);
        let view = s.view(PLANNER, 3).unwrap();
        assert!(
            view.iter()
                .any(|r| r.line() == "Accepted · Shed foundation at (0, 0, 0) m")
        );
        assert_eq!(ghosts(&s, 3), 4);
        let kept = s.store.revision();
        let said = s.discard();
        assert!(said.contains("6 scenario edits dropped; the accepted revision is equal"));
        assert_eq!(s.store.revision(), kept);
        assert_eq!(s.store.receipts().count(), 1);
    }
}
