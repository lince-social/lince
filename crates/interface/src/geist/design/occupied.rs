//! Local review of one household solver result and the site it actually
//! occupies. A room is never written separately from its stock and scene.
use super::*;
use lince_laboratory::geist::{
    adoption::Manifest,
    archive,
    goals::Session,
    site::Study,
    worker::{self, Capture, Evidence, Subject},
};
use lince_scene::doc::DocOp;
use std::collections::BTreeMap;

pub(super) fn launcher(scratch: &Path) -> Result<Launcher, String> {
    #[cfg(test)]
    if let Some(worker) = std::env::var_os("LINCE_GEIST_TEST_WORKER") {
        return Ok(Launcher::new(worker, vec![lince_worker::CHILD_COMMAND.into()], scratch));
    }
    Launcher::this_program(scratch).map_err(error)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Draft {
    study: Box<Study>,
    extents_m: BTreeMap<u64, [f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    observation: Option<Box<project::Observation>>,
}

pub(crate) fn occupied_args() -> Value {
    let extents_m = [
        [0.22, 0.10, 0.34], [0.04, 0.04, 1.0], [0.04, 0.04, 1.0],
        [0.18, 0.18, 0.24], [0.46, 0.48, 0.88], [0.38, 0.34, 0.05],
        [0.64, 0.05, 0.04], [0.12, 0.12, 0.05], [0.45, 0.04, 0.02],
    ].into_iter().enumerate().map(|(i, v)| (1_000_000 + i as u64, v)).collect();
    json!({"occupied":Draft{study:Box::default(),extents_m,observation:None}})
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Visit {
    Comparison,
    Resume,
    Viewer,
    Package,
}

pub(super) enum Publication {
    Native(NativeReview),
    Occupied(project::OccupiedReview, Box<Study>),
}

impl Publication {
    pub(super) fn operations(&self) -> &[DocOp] {
        match self {
            Self::Native(r) => r.operations(),
            Self::Occupied(r, _) => r.operations(),
        }
    }

    pub(super) fn operations_digest(&self) -> Digest {
        match self {
            Self::Native(r) => r.operations_digest(),
            Self::Occupied(r, _) => r.operations_digest(),
        }
    }

    pub(super) fn keep(&self, branch: &mut Branch<'_>, model: &mut ModelStore,
                       validate: impl FnOnce(&Manifest, &[DocOp]) -> Result<(), String>)
        -> Result<Digest, String> {
        match self {
            Self::Native(r) => r.keep(branch, model, validate),
            Self::Occupied(r, study) => r.keep(branch, model, study, validate),
        }
    }
}

fn summary(room: &Capture, offset: usize, limit: usize) -> Result<Value, String> {
    let Evidence::Household(h) = &room.report.evidence else {
        return Err("Select a household experiment".into());
    };
    let plan = h.site.alternatives.get(h.index).ok_or("Missing selected plan")?;
    let from = offset.min(h.timeline.len());
    let end = from.saturating_add(limit.clamp(1, 256)).min(h.timeline.len());
    let controlled = &h.visit.actual.visit;
    Ok(json!({
        "summary":room.report.summary, "selected":h.index, "alternatives":h.site.alternatives.len(),
        "site_m":plan.layout.site, "rotated":plan.layout.rotated, "inventory":h.inventory,
        "stock_revision":h.ledger.revision(),"imported_g":h.inventory.iter().map(|i|i.grams).sum::<u64>(),
        "first_difference_ns":h.visit.difference_ns, "clock_working":h.clock.working,
        "impulses":controlled.impulses, "override_edges":controlled.override_edges.len(),
        "ordinary_edges":h.visit.ordinary.visit.override_edges.len(),
        "samples":&h.timeline[from..end], "next":(end<h.timeline.len()).then_some(end),
        "sample_count":h.timeline.len(), "checkpoint_equal":h.visit.checkpoint_equal,
        "replay_equal":h.visit.replay_equal,
    }))
}

impl Work {
    pub(super) fn scope_occupied(&self) -> Result<(), String> {
        let allowed: &[&str] = if self.args.occupied.is_some() {
            if !matches!(self.call.member.as_str(), "preview" | "keep") {
                return Err("Preview or keep the occupied site as a single design".into());
            }
            &["occupied", "offset", "limit", "head", "revision"]
        } else if self.args.visit.is_some() {
            if self.call.member != "project" {
                return Err("Read an occupied visit through the project".into());
            }
            &["visit", "offset", "limit", "head"]
        } else {
            return Ok(());
        };
        if !self.call.args.as_object().is_some_and(|a| a.keys().all(|k| allowed.contains(&k.as_str()))) {
            return Err("Review occupied sites separately from other scene edits and readings".into());
        }
        Ok(())
    }

    pub(super) fn occupied(&self, mut draft: Draft, launcher: &Launcher, branch: &Branch<'_>,
                           model: &ModelStore, head: Option<Digest>, tx: Digest)
        -> Result<(Publication, Option<String>, Value), String> {
        if self.project(branch, head)?.is_some() {
            return Err("Choose a fresh branch for the complete site, inventory and room".into());
        }
        let subject = &self.call.subject;
        if let Some(observation) = draft.observation.take() {
            let mut world = project::World::surveyed(subject, &draft.study)?;
            world.observations.clear();
            let observed = project::run(launcher,
                &Request::new(world, vec![Operation::Observe(observation)]), &self.cancel)?;
            let Some(project::Outcome::Observed(review)) = observed.receipts.first().map(|r| &r.outcome) else {
                return Err("Review a registered survey before furnishing the site".into());
            };
            *draft.study = observed.world.reviewed_study(review, &draft.study)?;
            self.cancelled()?;
        }
        let source = Subject::Household(draft.study.clone());
        let experiment = source.draft();
        let mut session = Session::new(source.resolve(experiment.clone())?)?;
        let room = worker::dispatch(launcher, &mut session, source, experiment, &self.cancel)?;
        self.cancelled()?;
        let request = Request::occupied(subject, &room, &draft.extents_m)?;
        let result = Verified::preview(launcher, &self.cancel, subject.clone(), head, request)?;
        let review = result.review_occupied(branch, model, self.actor, tx, &room, &draft.extents_m)?;
        let impact = if matches!(self.decision, Decision::Apply { .. }) {
            Value::Null
        } else {
            json!({"before":inventory(Some(&result.candidate().input.world))?,
                   "after":inventory(Some(&result.candidate().reply.world))?,
                   "camera":draft.study.capture.camera,"calibration":draft.study.calibration,
                   "grant":draft.study.grant,"visit":summary(&room, self.args.offset, 8)?})
        };
        let source = name(&(result.candidate().reply.source, review.replay_digest()))?;
        Ok((Publication::Occupied(review, draft.study), Some(source), impact))
    }

    pub(super) fn visit(&self, branch: &Branch<'_>, head: Option<Digest>, view: Visit, scratch: &Path)
        -> Result<Value, String> {
        let head = head.ok_or("Keep the occupied site before reopening its visit")?;
        let (state, room) = Reply::load_occupied(branch, head)?;
        self.cancelled()?;
        let result = match view {
            Visit::Viewer => serde_json::from_slice(&archive::public_view(&room)?).map_err(error),
            Visit::Package => Ok(json!({"head":head,"format":"native",
                "data":project::SitePackage::export(head, state)?})),
            Visit::Resume | Visit::Comparison => {
                let resumed = matches!(view, Visit::Resume);
                let room = if resumed {
                    let launcher = launcher(scratch)?;
                    let mut session = Session::new(room.input.subject.resolve(room.input.draft.clone())?)?;
                    let replay = room.redispatch(&launcher, &mut session, &self.cancel)?;
                    if digest(&room.report)? != digest(&replay.report)? {
                        return Err("The checkpoint no longer reproduces this room".into());
                    }
                    replay
                } else {
                    room
                };
                self.cancelled()?;
                Ok(json!({"head":head, "resumed_in_worker":resumed,
                    "visit":summary(&room, self.args.offset, self.args.limit.unwrap_or(32))?}))
            }
        }?;
        tokio::runtime::Handle::current()
            .block_on(self.engine.require_permission(None, "record:read")).map_err(error)?;
        self.cancelled()?;
        if branch.head()? != Some(head) {
            return Err("The design changed while reopening the visit".into());
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::harness::headless_content;

    mod identity {
        include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/support/karma.rs"));
    }

    #[test]
    #[ignore = "requires the prebuilt bounded worker"]
    fn occupied_review_has_a_separate_authorized_visit() {
        std::env::var_os("LINCE_GEIST_TEST_WORKER").expect("Select the prebuilt worker");
        let (content, _) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2)
            .thread_stack_size(16 << 20).enable_all().build().unwrap();
        runtime.block_on(async {
            let engine = Arc::new(identity::engine().await);
            let owner = Design {
                simulations:Default::default(),
                root:dir.path().to_owned(), engine:Arc::downgrade(&engine),
                poster:content.w.poster(), capacity:Arc::new(tokio::sync::Semaphore::new(1)),
            };
            let template = owner.handle(None, Intent::Describe(None)).await.unwrap();
            let mut args = template["occupied"]["preview_or_keep"].clone();
            let study = Study::default();
            args["occupied"]["observation"] = json!(project::Observation {
                pin:study.capture, now_ns:study.now_ns, max_age_ns:study.max_age_ns,
                match_radius_m:0.1, source:project::Source::Views {
                    registration:study.registration, views:lince_laboratory::geist::site::synthetic_views(),
                },
            });
            let call = |member:&str, args:Value| Call {
                subject:"occupied design".into(), owner:"design".into(), member:member.into(),
                args, part:vec![], version:1,
            };
            let keep = call("keep",args.clone());
            assert!(owner.handle(Some("visitor"),Intent::Check(keep.clone())).await.is_err());
            let mut mixed = args.clone();
            mixed["workspace"] = json!(true);
            assert!(owner.handle(None,Intent::Check(call("keep",mixed))).await.is_err());
            let preview = owner.handle(None,Intent::Read(call("preview",args.clone()))).await.unwrap();
            assert_eq!(preview["impact"]["visit"]["inventory"].as_array().unwrap().len(),9);
            let checked = owner.handle(None,Intent::Check(keep.clone())).await.unwrap();
            assert_eq!(checked["guard"]["edit"],preview["guard"]["edit"]);
            assert_eq!(checked["guard"]["source"],preview["guard"]["source"]);
            let apply = |call:Call, review:&Value, ticket:&str| Intent::Apply {
                call, guard:review["guard"].clone(), ticket:ticket.to_owned(),
                binding:nucleus::geist::Revision {uid:nucleus::new_uid("design"),revision:1},
                expires_at_ms:now().saturating_add(180_000),
            };
            args["occupied"]["extents_m"]["1000004"][2] = json!(1.0);
            assert!(owner.handle(None,apply(call("keep",args),&checked,"edited")).await.is_err());
            let empty = owner.handle(None,Intent::Read(call("project",json!({})))).await.unwrap();
            assert_eq!(empty["empty"],true);
            let saved = owner.handle(None,apply(keep.clone(),&checked,"adopt")).await.unwrap();
            assert_eq!(saved["replayed"],false);
            let again = owner.handle(None,apply(keep,&checked,"adopt")).await.unwrap();
            assert_eq!(again["head"],saved["head"]);
            assert_eq!(again["replayed"],true);
            let read = |mode:&str| Intent::Read(call("project",json!({
                "head":saved["head"],"visit":mode,"limit":2,
            })));
            let original = owner.handle(None,read("comparison")).await.unwrap();
            let resumed = owner.handle(None,read("resume")).await.unwrap();
            assert_eq!(original["visit"],resumed["visit"]);
            assert_eq!(resumed["visit"]["samples"].as_array().unwrap().len(),2);
            assert_eq!(resumed["visit"]["next"],2);
            assert_eq!(resumed["resumed_in_worker"],true);
            let visitor = owner.handle(None,read("viewer")).await.unwrap();
            assert_eq!(visitor.as_object().unwrap().len(),4);
            assert!(visitor.get("head").is_none() && visitor.get("inventory").is_none());
            let package = owner.handle(None,read("package")).await.unwrap();
            let archived:project::SitePackage = serde_json::from_value(package["data"].clone()).unwrap();
            assert!(archived.draft("offline recreation".into(),938).is_ok());
            let undo = call("undo",json!({"head":saved["head"]}));
            let checked = owner.handle(None,Intent::Check(undo.clone())).await.unwrap();
            owner.handle(None,apply(undo,&checked,"undo")).await.unwrap();
            assert!(owner.handle(None,read("resume")).await.is_err());
        });
    }
}
