//! Document control lives with the selected Castle. Observations and
//! demonstrations are exported by an explicit user action. The Laboratory
//! never receives a live store or permission to publish an edit.
use super::owner;
use super::{Bench, Castle, Lifetime, NodeIdx, Path, Rc, RtExt, World, look, run};
use crate::driver::action_binding::controller::policy::{NOTICE, Policy};
use lince_journal::model::{ModelStore, Revision};
use lince_laboratory::geist::{
    Digest,
    control::{
        Command, Decision, Feature, Mode,
        scene::{self, Scene, Selection},
        store::{self, Snapshot},
    },
    short,
};
use lince_scene::doc::{Document, Occurrence};

#[cfg(test)]
mod tests;

const LIST: &str = "List scene parts";
const INSPECT: &str = "Inspect scene channels";
const OFFER: &str = "Send selection to Geist";
const TEACH: &str = "Record next edit";
const TARGET: &str = "Record example values";
const CHECK: &str = "Review scene controller";
const RUN: &str = "Run scene controller";
const KEEP: &str = "Keep scene result";
const UNDO: &str = "Undo scene result";
pub(super) const RELEASE: &str = "Release scene controller";

const ACTIONS: &[&[&str]] = &[
    &[LIST, INSPECT, OFFER],
    &[TEACH, TARGET],
    &[CHECK, RUN, RELEASE],
    &[KEEP, UNDO],
];

pub(super) fn owns(action: &str) -> bool {
    ACTIONS
        .iter()
        .chain(owner::ACTIONS)
        .any(|row| row.contains(&action))
}

pub(super) fn build<B: Bench>(w: &mut World, body: NodeIdx, castle: &Rc<Castle<B>>) {
    look::paragraph(w, body, look::BODY, look::INK, "Scene controller");
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::MUTED,
        "Choose parts by name, number or stable @path, separated by commas. Use ? for observation only, such as Arm, ?Base. * selects all top-level parts. List scene parts shows reusable paths. Send a selection to Laboratory, open Geist and choose Use selection. Keep a controller there to try it here.",
    );
    let mut fields = vec![
        look::field(w, body, "Scene selection", B::SELECTION, 1024),
        look::field(w, body, "Teaching episode", "1", 20),
        look::field(w, body, "Example outputs (index=value)", "0=0.25", 2048),
        look::field(w, body, "Controller periods", "1", 5),
        look::field(w, body, "Catalog page", "1", 6),
        look::field(w, body, "Scene model socket (optional)", "", 256),
    ];
    look::paragraph(w, body, look::SMALL, look::MUTED, NOTICE);

    for buttons in ACTIONS {
        let row = look::wrap_row(w, body);
        for action in buttons.iter().copied() {
            let c = castle.clone();
            look::button(w, row, action, move |w| run(w, &c, Some(action)));
        }
    }
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::MUTED,
        "Record an ordinary edit or enter example values in channel units. Walls round to the nearest micrometre. Start a new episode for each independent run. Review first, then run one or more periods privately. Keep writes a single design edit. Release discards the trial and stops recording.",
    );
    look::paragraph(
        w,
        body,
        look::BODY,
        look::INK,
        "Physical motion and redesign",
    );
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::MUTED,
        "Set Controller periods above. For contact and linked motion, supply boxes by selection index. For example, choose Arm, ?Base and enter {\"boxes\":{\"0\":{},\"1\":{}}} to use the existing hinge on a fixed support. Add hinges to close a loop. Without boxes, motion uses independent coordinates. Include an optional redesign first. Forces and torques repeat each period. Impulses act once. Use full settings JSON for a moving Area, waves or different bodies. Preview before keeping. Use Release scene controller to cancel and Undo scene result to revert.",
    );
    for &(label, initial) in owner::FIELDS {
        fields.push(look::field(w, body, label, initial, 8192));
    }
    *castle.controls.borrow_mut() = fields;
    for buttons in owner::ACTIONS {
        let row = look::wrap_row(w, body);
        for action in buttons.iter().copied() {
            let c = castle.clone();
            look::button(w, row, action, move |w| run(w, &c, Some(action)));
        }
    }
    look::paragraph(w, body, look::SMALL, look::MUTED,
        "Move object follows a straight path and releases at rest. Add momentum fires once at the specified offset. Run motion program repeats the saved sequence on simulation time. Replaying a trace never applies another action.");
    look::paragraph(w, body, look::SMALL, look::MUTED,
        "Choose one rail occurrence and attach a local drive to make its target available to Rules. The drive uses your mass, period and limits. Preview rail target runs the same motor here. Remove rail drive or Release scene controller to revoke it.");
    castle.player.build(w, body);
    let review = castle.review;
    look::status(w, body, "Scene controller status", move |w| w.get(review));
}

#[derive(Default)]
pub(super) struct Host {
    catalog: Option<Catalog>,
    teaching: Option<Lesson>,
    trial: Option<Trial>,
    pub(super) status: String,
    pub(super) proposal: Option<owner::Proposal>,
    pub(super) motor: Option<owner::Motor>,
    pub(super) groups: owner::Groups,
}

struct Catalog {
    revision: Revision,
    seen: u64,
    entries: Vec<(Occurrence, String)>,
}

struct Lesson {
    before: Scene,
    selection: Vec<Selection>,
    episode: u64,
}

struct Trial {
    scene: Scene,
    digest: Digest,
    periods: u64,
    // None is the private result of validating the shadow commands through
    // the owner, before any live step has been authorized.
    controller: Option<Policy>,
    last: Decision,
}

fn running(lifetime: Option<&Lifetime>) -> bool {
    lifetime.is_none_or(|l| !l.closed() && !l.releasing())
}

fn episode(fields: &[String]) -> Result<u64, String> {
    fields
        .get(1)
        .and_then(|s| s.trim().parse().ok())
        .ok_or_else(|| "Enter a nonnegative episode number".into())
}

fn examples(fields: &[String]) -> Result<Vec<Command>, String> {
    let text = fields.get(2).ok_or("Enter output index=value pairs")?;
    pairs(text)
}

pub(super) fn pairs(text: &str) -> Result<Vec<Command>, String> {
    let mut values = Vec::new();
    for item in text.split(',') {
        let (p, v) = item
            .split_once('=')
            .ok_or("Use index=value pairs, such as 0=0.1, 1=-0.25")?;
        values.push(Command {
            port: p.trim().parse().map_err(|_| "Expected an output index")?,
            value: v.trim().parse().map_err(|_| "Expected an output number")?,
        });
    }
    values.sort_unstable_by_key(|c| c.port);
    Ok(values)
}

pub(super) fn page(
    items: impl Iterator<Item = String>,
    fields: &[String],
) -> Result<String, String> {
    const WIDTH: usize = 12;
    let n = fields
        .get(4)
        .map_or("1", |s| s.trim())
        .parse::<usize>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or("Catalog pages start at 1")?;
    let skip = (n - 1).checked_mul(WIDTH).ok_or("Page number too large")?;
    let mut rows = items.skip(skip).take(WIDTH + 1).collect::<Vec<_>>();
    if rows.is_empty() {
        return Err("No entries on this page".into());
    }
    if rows.len() > WIDTH {
        rows[WIDTH] = format!("More on page {}", n + 1);
    }
    Ok(rows.join(" · "))
}

/// Numeric choices are resolved against the current occurrence catalog on
/// each invocation. Retained lessons and trials compare durable paths too.
pub(super) fn catalog(doc: &Document) -> Result<Vec<(Occurrence, String)>, String> {
    let mut entries = Vec::new();
    for &slot in doc.placements.keys() {
        let mut path = Vec::<String>::new();
        for at in doc.occurrences(slot).map_err(|e| e.to_string())? {
            let key = doc.shown(&at).ok_or("Missing part")?;
            let name = &doc.definitions[&key].name;
            path.truncate(at.path.len());
            path.push(name.to_string());
            entries.push((at, path.join("/")));
            if entries.len() > 65536 {
                return Err("The local catalog exceeds 65536 occurrences".into());
            }
        }
    }
    Ok(entries)
}

pub(super) fn path(at: &Occurrence) -> String {
    let mut value = at.placement.pid().ulid();
    for child in &at.path {
        value.push('/');
        value.push_str(&child.pid().ulid());
    }
    value
}

pub(super) fn resolve(
    entries: &[(Occurrence, String)],
    fields: &[String],
) -> Result<Vec<Selection>, String> {
    let text = fields.first().ok_or("Choose a scene part")?;
    let mut selected = Vec::new();
    for name in text.split(',').map(str::trim) {
        let writable = !name.starts_with('?');
        let name = name.strip_prefix('?').unwrap_or(name).trim();
        if name == "*" {
            selected.extend(
                entries
                    .iter()
                    .filter(|(at, _)| at.path.is_empty())
                    .map(|(at, _)| Selection {
                        occurrence: at.clone(),
                        writable,
                    }),
            );
        } else {
            let found = if let Some(address) = name.strip_prefix('@') {
                let mut keys = address.split('/').map(lince_scene::Pid::from_ulid);
                let id = keys.next().flatten().ok_or("Choose an exact @occurrence path")?;
                let children = keys.collect::<Option<Vec<_>>>().ok_or("Invalid child identity")?;
                entries.iter().find(|(at, _)| at.placement.pid() == id
                    && at.path.iter().map(|slot| slot.pid()).eq(children.iter().copied()))
            } else if let Ok(index) = name.trim_start_matches('#').parse::<usize>() {
                index.checked_sub(1).and_then(|i| entries.get(i))
            } else {
                let mut matching = entries.iter().filter(|(_, s)| s.eq_ignore_ascii_case(name));
                let first = matching.next();
                if matching.next().is_some() {
                    return Err(format!(
                        "{name} is ambiguous. Choose its @path from List scene parts."
                    ));
                }
                first
            };
            let (at, _) = found
                .ok_or_else(|| format!("Unknown scene part {name}. Choose List scene parts."))?;
            selected.push(Selection {
                occurrence: at.clone(),
                writable,
            });
        }
        if selected.len() > scene::MAX_TARGETS {
            return Err("Select fewer scene parts".into());
        }
    }
    Ok(selected)
}

fn number(x: f64) -> String {
    if x != 0. && !(1e-5..1e7).contains(&x.abs()) {
        format!("{x:.8e}")
    } else {
        x.to_string()
    }
}

fn channels(scene: &Scene, fields: &[String]) -> Result<String, String> {
    let schema = scene.channels();
    page(
        schema.inputs.iter().enumerate().map(|(i, ch)| {
            let access = if i < schema.outputs.len() {
                "control"
            } else {
                "observe"
            };
            let bounds = if i < schema.outputs.len() {
                format!(" [{} … {}]", number(ch.min), number(ch.max))
            } else {
                String::new()
            };
            format!(
                "#{i} {access} {} = {} {}{bounds}",
                ch.name,
                number(scene.observations()[i]),
                ch.unit,
            )
        }),
        fields,
    )
}

fn record(dir: &Path, before: &Scene, after: &Scene, episode: u64) -> Result<String, String> {
    if before.channels() != after.channels() {
        return Err("The schema changed during this example. Send the new selection first.".into());
    }
    store::capture(
        dir,
        before.channels(),
        before.observations(),
        Some(after.targets()),
        episode,
    )?;
    Ok(format!(
        "Recorded episode {episode} · {} inputs and {} outputs",
        before.observations().len(),
        after.targets().len()
    ))
}

impl Host {
    pub(super) fn retire(&mut self) -> bool {
        if self.proposal.as_ref().is_some_and(|p| p.revoked()) {
            self.proposal = None;
            self.status = "Preview released · accepted design unchanged".into();
            true
        } else {
            false
        }
    }

    pub(super) fn review(&self) -> String {
        if self.status.is_empty() {
            "No scene controller active".into()
        } else {
            self.status.clone()
        }
    }

    pub(super) fn reset(&mut self) {
        if let Some(proposal) = self.proposal.take() {
            proposal.cancel();
        }
        self.teaching = None;
        if let Some(mut trial) = self.trial.take()
            && let Some(mut c) = trial.controller.take()
        {
            let _ = c.release(&mut trial.scene);
        }
    }

    /// Native actions keep their existing status labels. A recorded example
    /// consumes exactly one accepted change and never captures a failed edit.
    pub(super) fn dispatch<B: Bench>(
        &mut self,
        owner: &mut B,
        dir: &Path,
        action: &str,
        fields: &[String],
        lifetime: Option<&Lifetime>,
    ) -> String {
        if action == RELEASE {
            self.motor = None;
            self.groups.clear();
            self.reset();
            self.status = "Released scene controller · accepted design unchanged".into();
            return self.status.clone();
        }
        if !owns(action) {
            let start = owner.model().map(|s| (s.revision(), s.seen()));
            let native = owner.act(action, fields);
            let end = owner.model().map(|s| (s.revision(), s.seen()));
            if start != end {
                let lesson = self.teaching.take();
                let active = self.trial.is_some() || self.proposal.is_some();
                self.reset();
                if let Some(lesson) = lesson {
                    let result = (|| {
                        let store = owner.model().ok_or("No open scene")?;
                        let after =
                            Scene::new(store, &lesson.selection)?.constrained(B::validate_model);
                        if !running(lifetime) {
                            return Err("Recording cancelled".into());
                        }
                        record(&laboratory(dir)?, &lesson.before, &after, lesson.episode)
                    })();
                    self.status = result
                        .unwrap_or_else(|why| format!("Edit kept · example unavailable · {why}"));
                } else if active {
                    self.status = "The design changed. Review the controller again.".into();
                }
            }
            return native;
        }
        let before = owner.model().map(|s| (s.revision(), s.seen()));
        let result = owner
            .model()
            .ok_or_else(|| "No open scene".to_owned())
            .and_then(|store| self.act::<B>(store, dir, action, fields, lifetime));
        if before != owner.model().map(|s| (s.revision(), s.seen())) {
            self.reset();
            owner.model_changed();
        }
        self.status = result.unwrap_or_else(|e| format!("Scene controller · {e}"));
        self.status.clone()
    }

    fn act<B: Bench>(
        &mut self,
        store: &mut ModelStore,
        dir: &Path,
        action: &str,
        fields: &[String],
        life: Option<&Lifetime>,
    ) -> Result<String, String> {
        if !running(life) {
            return Err("Scene action cancelled".into());
        }
        if owner::ACTIONS.iter().any(|r| r.contains(&action)) {
            return owner::native::<B>(self, store, dir, action, fields, &|| !running(life));
        }
        if action == UNDO {
            let receipt = scene::undo(store, dir, || running(life))?;
            return Ok(format!("Undid scene result · receipt {}", receipt.seq));
        }
        let revision = store.revision();
        let seen = store.seen();
        if self
            .catalog
            .as_ref()
            .is_none_or(|c| c.revision != revision || c.seen != seen)
        {
            self.catalog = Some(Catalog {
                revision,
                seen,
                entries: catalog(store.document())?,
            });
        }
        let entries = &self
            .catalog
            .as_ref()
            .ok_or("Missing scene catalog")?
            .entries;
        if action == LIST {
            return page(
                entries
                    .iter()
                    .enumerate()
                    .map(|(i, (at, name))| format!("#{} {name} @{}", i + 1, path(at))),
                fields,
            );
        }
        let selected = resolve(entries, fields)?;
        if self
            .trial
            .as_ref()
            .is_some_and(|t| !t.scene.current(store) || !t.scene.matches(&selected))
            || self
                .teaching
                .as_ref()
                .is_some_and(|l| !l.before.current(store) || l.selection != selected)
        {
            self.reset();
        }
        let lab = laboratory(dir)?;
        let socket = fields.get(5).map_or("", |s| s.trim());
        if matches!(action, KEEP | RUN) {
            let trial = self
                .trial
                .as_mut()
                .ok_or("Review the scene controller on this selection first")?;
            let deployment = store::attached(&lab, trial.scene.channels())?;
            if deployment.identity(socket)? != trial.digest {
                self.reset();
                return Err("The installed controller changed. Review it again.".into());
            }
            if action == KEEP {
                if trial.controller.is_none() {
                    return Err("Run the reviewed controller before keeping it".into());
                }
                let receipt = trial
                    .scene
                    .keep(store, dir, trial.digest, trial.periods, || running(life))?;
                return Ok(format!(
                    "Kept scene result · receipt {} · controller {}",
                    receipt.seq,
                    short(trial.digest)
                ));
            }
            let count = fields
                .get(3)
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|n| (1..=1024).contains(n))
                .ok_or("Choose 1 to 1024 periods per run")?;
            let result = trial.run::<B>(store, &selected, &deployment, count, life, socket);
            if result.is_err() {
                self.reset();
            }
            return result;
        }
        if action == INSPECT
            && let Some(scene) = self.proposal.as_ref().and_then(|p| p.view(store))
            && scene.matches(&selected)
        {
            return channels(scene, fields);
        }
        if action == INSPECT
            && let Some(trial) = &self.trial
        {
            return channels(&trial.scene, fields);
        }
        let mut scene = Scene::new(store, &selected)?.constrained(B::validate_model);
        if !running(life) {
            return Err("Scene action cancelled".into());
        }
        match action {
            INSPECT => channels(&scene, fields),
            OFFER => {
                store::offer(&lab, &Snapshot::capture(&scene)?)?;
                Ok(format!(
                    "Sent selection to Geist · {} observations and {} outputs · choose Use selection",
                    scene.observations().len(),
                    scene.targets().len()
                ))
            }
            TEACH => {
                let episode = episode(fields)?;
                self.reset();
                self.teaching = Some(Lesson {
                    before: scene,
                    selection: selected,
                    episode,
                });
                Ok(format!(
                    "Recording episode {episode} · make one ordinary edit on this bench"
                ))
            }
            TARGET => {
                let mut after = Scene::new(store, &selected)?.constrained(B::validate_model);
                after.apply(&examples(fields)?)?;
                record(&lab, &scene, &after, episode(fields)?)
            }
            CHECK => {
                self.reset();
                let deployment = store::attached(&lab, scene.channels())?;
                let mut c = deployment.controller(&scene, Mode::Shadow, socket)?;
                let last = c.tick(&mut scene, 0, || !running(life))?;
                // Validate the proposal on this private copy. A shadow tick
                // alone never constitutes design approval.
                scene.apply(c.commands())?;
                let digest = deployment.identity(socket)?;
                let result = describe(
                    "Reviewed scene controller",
                    &scene,
                    c.commands(),
                    digest,
                    1,
                    last,
                );
                if !running(life) {
                    return Err("Review cancelled".into());
                }
                self.trial = Some(Trial {
                    scene,
                    digest,
                    periods: 0,
                    controller: None,
                    last,
                });
                Ok(result)
            }
            _ => Err("Unknown scene control".into()),
        }
    }
}

pub(super) fn laboratory(dir: &Path) -> Result<std::path::PathBuf, String> {
    Ok(dir
        .parent()
        .and_then(Path::parent)
        .ok_or("No Laboratory folder")?
        .join("geist"))
}

fn describe(
    verb: &str,
    scene: &Scene,
    commands: &[Command],
    hash: Digest,
    periods: u64,
    decision: Decision,
) -> String {
    let mut result = format!(
        "{verb} · {} · {periods} periods · {decision:?}",
        short(hash)
    );
    for cmd in commands.iter().take(6) {
        let ch = &scene.channels().outputs[cmd.port];
        result.push_str(&format!(
            " · {} = {} {}",
            ch.name,
            number(scene.targets()[cmd.port]),
            ch.unit
        ));
    }
    if commands.len() > 6 {
        result.push_str(" · Inspect scene channels for the complete result");
    }
    result
}

impl Trial {
    fn run<B: Bench>(
        &mut self,
        store: &ModelStore,
        selected: &[Selection],
        d: &store::Installed,
        count: u64,
        life: Option<&Lifetime>,
        socket: &str,
    ) -> Result<String, String> {
        if self.controller.is_none() {
            let mut scene = Scene::new(store, selected)?.constrained(B::validate_model);
            let mut controller = d.controller(&scene, Mode::Live, socket)?;
            let decision = controller.tick(&mut scene, 0, || !running(life))?;
            if socket.is_empty()
                && (scene.preview() != self.scene.preview()
                    || (self.last != decision
                        && !matches!(
                            (self.last, decision),
                            (Decision::Proposed, Decision::Applied)
                        )))
            {
                return Err(
                    "The live result disagreed with review. The design is unchanged.".into(),
                );
            }
            self.scene = scene;
            self.controller = Some(controller);
            self.last = decision;
            self.periods = 1;
        } else {
            self.advance(d, life)?;
        }
        for _ in 1..count {
            self.advance(d, life)?;
        }
        if !running(life) {
            return Err("Run cancelled".into());
        }
        Ok(describe(
            "Ran scene controller",
            &self.scene,
            self.controller
                .as_ref()
                .ok_or("No live controller")?
                .commands(),
            self.digest,
            self.periods,
            self.last,
        ))
    }

    fn advance(&mut self, d: &store::Installed, life: Option<&Lifetime>) -> Result<(), String> {
        if !running(life) {
            return Err("Run cancelled".into());
        }
        let now = self
            .periods
            .checked_mul(d.binding().period_ns)
            .ok_or("Scene time overflow")?;
        let c = self.controller.as_mut().ok_or("No live controller")?;
        self.last = c.tick(&mut self.scene, now, || !running(life))?;
        self.periods = self.periods.checked_add(1).ok_or("Scene period overflow")?;
        Ok(())
    }
}
