//! Host-side adoption. The owner of the live source supplies it again, plus a grant
//! predicate evaluated at the publication boundary. A capture is never an authority.
use super::adoption::{Branch, Manifest, Product, Proposal};
use super::worker::{Capture, Evidence, Subject};
use super::{Digest, digest, encode};
use std::collections::BTreeMap;

pub struct Selection {
    pub index: usize,
    pub parent: Option<Digest>,
    pub actor: Digest,
    pub transaction: Digest,
}

impl Capture {
    /// An initial viewing position is never itself permission to publish.
    pub fn initial_selection(&self) -> usize {
        match &self.report.evidence {
            Evidence::Wind(w) => w.frontier.first().copied().unwrap_or(0),
            Evidence::Site(s) => s.frontier.first().copied().unwrap_or(0),
            Evidence::Chair(c) => c.branches.len().saturating_sub(1),
            Evidence::Bridge(b) => b
                .trials
                .iter()
                .position(|t| {
                    [&t.centered, &t.offset, &t.released]
                        .iter()
                        .all(|r| r.outcome == super::scenarios::bridge::Outcome::Passive)
                })
                .unwrap_or(0),
            _ => 0,
        }
    }

    pub fn alternatives(&self) -> usize {
        match &self.report.evidence {
            Evidence::Wind(w) => w.candidates.len(),
            Evidence::Site(s) => s.alternatives.len(),
            Evidence::Chair(c) => c.branches.len(),
            Evidence::Bridge(b) => b.trials.len(),
            _ => 1,
        }
    }

    pub fn prepare(&self, live: &Subject, selection: Selection) -> Result<Proposal, String> {
        self.report.verify_origin()?;
        let experiment = live.resolve(self.input.draft.clone())?;
        if self.input.ticket.trial == 0
            || self.input.ticket.trial > self.input.draft.budget.trials
            || self.report.steps > self.input.draft.budget.steps
            || self.report.steps > live.cost(&experiment)?.steps
            || self.report.material_g > self.input.draft.budget.material_g
            || self.report.ticket != self.input.ticket
            || self.report.ticket.task != experiment.id()?
            || self.report.source != experiment.offer().base
            || encode(live)? != encode(&self.input.subject)?
        {
            return Err("source or trial has changed".into());
        }
        let mut products = BTreeMap::from([(Product::Evidence, encode(self)?)]);
        let mut reservations = BTreeMap::new();
        let index = selection.index;
        if index >= self.alternatives() {
            return Err("selection is outside the result".into());
        }
        products.insert(Product::Selection, encode(&index)?);
        match (&self.report.evidence, live) {
            (Evidence::Site(report), Subject::Site(study)) => {
                let bytes = report.prepare(study, index)?;
                let p = &report.alternatives[index];
                reservations = p.reservations.clone();
                products.insert(Product::Scene, bytes);
                products.insert(Product::Ledger, encode(&p.ledger)?);
                products.insert(Product::State, encode(&p.steps)?);
            }
            (Evidence::Wind(report), Subject::Wind | Subject::WindTrial(_)) => {
                let candidate = report.candidates.get(index).ok_or("no such wind branch")?;
                // Reconstruct the bounded grid from the current permissions. Neither a
                // forged score nor an injected branch can authorize a live redesign.
                if !live.campaign(&experiment)?.permits(index, candidate)? {
                    return Err("failed, altered or unauthorized wind branch".into());
                }
                products.insert(Product::Scene, encode(&candidate.design)?);
                products.insert(Product::State, encode(&candidate.results)?);
                if candidate.mode.controlled() {
                    let [k, c] = candidate.gains;
                    let rule = super::learning::karma::Controller::new(k, c, true)?;
                    let bytes = super::learning::package::export_rule(rule.rule())?;
                    let schedule = candidate.results[0].swap_ns;
                    products.insert(
                        Product::Binding,
                        encode(&(
                            candidate.mode,
                            schedule,
                            digest(&bytes),
                            rule.rule().period_ns,
                            experiment.id()?,
                        ))?,
                    );
                    products.insert(Product::Policy, bytes);
                }
            }
            (Evidence::Household(h), Subject::Household(study)) => {
                let scene = h.site.prepare(study, h.index)?;
                let plan = &h.site.alternatives[h.index];
                h.verify_occupancy(study)?;
                let material = h
                    .site
                    .alternatives
                    .iter()
                    .try_fold(h.ledger.drawn_g()?, |peak, p| {
                        p.ledger.drawn_g().map(|g| peak.max(g))
                    })?;
                if !self.report.feasible
                    || h.steps != self.report.steps
                    || self.report.material_g != material
                {
                    return Err("Occupied-site feasibility or resource evidence changed".into());
                }
                reservations = plan.reservations.clone();
                products.insert(Product::Scene, scene);
                products.insert(Product::Ledger, encode(&h.ledger)?);
                products.insert(Product::Binding, encode(&h.inventory)?);
                products.insert(Product::State, encode(&h.visit.actual.visit)?);
            }
            (
                Evidence::Learning(report),
                Subject::Learn(_) | Subject::Epoch(_) | Subject::Lesson(_) | Subject::Rule { .. },
            ) => {
                use super::learning::{Study, package, training::Trainer};
                if let Some(bytes) = &report.checkpoint {
                    if !matches!(
                        live,
                        Subject::Epoch(_)
                            | Subject::Learn(Study::Swing { .. } | Study::Resume { .. })
                    ) {
                        return Err("unexpected optimizer state".into());
                    }
                    Trainer::resume(bytes)?;
                    products.insert(Product::State, bytes.clone());
                }
                if let Some(bytes) = &report.artifact {
                    if package::is_wind(bytes) {
                        package::offline_rule(bytes)?;
                    } else {
                        package::Prepared::open(bytes)?;
                    }
                    if let Subject::Learn(Study::Replay { artifact, .. }) = live
                        && artifact != bytes
                    {
                        return Err("replay policy differs from its source".into());
                    }
                    products.insert(Product::Policy, bytes.clone());
                }
            }
            (Evidence::Room(room), Subject::Room { .. }) => {
                if !room.checkpoint_equal
                    || !room.replay_equal
                    || !self.report.feasible
                    || !self.replay()?
                {
                    return Err("room goal unmet or replay incomplete".into());
                }
                products.insert(Product::Binding, encode(live)?);
                products.insert(Product::State, encode(&room.actual.visit)?);
            }
            (Evidence::Engineering(e), Subject::Engineering | Subject::Assembly(_)) => {
                if !self.report.feasible || !self.replay()? {
                    return Err("unverified assembly or layout".into());
                }
                let dx = if let Subject::Assembly(a) = live {
                    a.board_dx_nm
                } else {
                    1_000_000
                };
                let board = lince_ecad::Document::reopen(&e.board.bytes)?;
                if board
                    .design()
                    .instances
                    .get(&5)
                    .is_none_or(|r| r.board_at[0] != e.board.x_nm)
                    || e.board.x_nm.checked_sub(e.board.original_x_nm) != Some(dx)
                {
                    return Err("invalid board placement".into());
                }
                products.insert(Product::Scene, e.board.bytes.clone());
                products.insert(Product::Layout, encode(&e.layout)?);
                products.insert(Product::State, encode(&(&e.bolts, &e.links, e.jaw_m))?);
            }
            (Evidence::Chair(c), Subject::Chair) => {
                let selected = &c.branches[index];
                if selected.passes < 8 {
                    return Err("chair failed one or more required loads".into());
                }
                products.insert(Product::Scene, encode(&selected.design)?);
                products.insert(Product::State, encode(&selected.trials)?);
                if !matches!(
                    selected.response,
                    super::scenarios::chair::Response::Passive
                ) {
                    products.insert(Product::Binding, encode(&selected.response)?);
                }
            }
            (Evidence::Bridge(b), Subject::Bridge) => {
                use super::scenarios::bridge::Outcome;
                let selected = &b.trials[index];
                if [&selected.centered, &selected.offset, &selected.released]
                    .iter()
                    .any(|r| r.outcome != Outcome::Passive)
                    || selected.arrangement.unresolved != 0
                    || !self.replay()?
                {
                    return Err("bridge failed a required passive crossing or replay".into());
                }
                products.insert(Product::Scene, encode(&selected.arrangement.placements)?);
                products.insert(Product::State, encode(&selected.arrangement)?);
            }
            (Evidence::Area(_), Subject::Area)
            | (Evidence::Clock(_), Subject::Clock)
            | (Evidence::Tank(_), Subject::Tank) => {
                products.insert(Product::State, encode(&self.report.evidence)?);
            }
            _ => return Err("evidence belongs to a different subject".into()),
        }
        Ok(Proposal {
            parent: selection.parent,
            actor: selection.actor,
            transaction: selection.transaction,
            source: self.report.source,
            reservations,
            products,
        })
    }
}

pub fn revalidate(m: &Manifest, current: &Subject) -> Result<(), String> {
    if current.offer()?.base != m.source {
        return Err("source changed during preparation".into());
    }
    if let Subject::Site(study) | Subject::Household(study) = current {
        for (&id, &revision) in &m.reservations {
            if !study.trees.iter().any(|tree| {
                tree.id == id && tree.revision == revision && tree.present && !tree.protected
            }) {
                return Err(format!("T{id:02} is unavailable or was remeasured"));
            }
        }
    } else if !m.reservations.is_empty() {
        return Err("unexpected site reservation".into());
    }
    Ok(())
}

pub fn reopen(branch: &Branch<'_>, root: Digest) -> Result<Capture, String> {
    let bytes = branch.product(root, Product::Evidence)?;
    let mut capture: Capture = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    // product() already checked the immutable blob against this generation.
    // A plain deserialization never grants publication authority.
    capture.report.pin()?;
    let manifest = branch.manifest(root)?;
    let experiment = capture.input.subject.resolve(capture.input.draft.clone())?;
    if experiment.id()? != capture.input.ticket.task
        || capture.input.ticket != capture.report.ticket
        || manifest.source != experiment.offer().base
        || capture.report.source != manifest.source
    {
        return Err("evidence does not match the selected experiment".into());
    }
    // Site preparation already replays the chosen layout and reconstructs
    // furnishings, ledger and reservations. Compare that single reconstruction
    // against the stored product bytes rather than running a second search.
    // Regenerate the selected products from the pinned input. An independent
    // digest per blob cannot detect mixing different candidates from one run.
    let selected = branch.product(root, Product::Selection)?;
    let index = serde_json::from_slice(&selected).map_err(|e| e.to_string())?;
    let expected = capture.prepare(
        &capture.input.subject,
        Selection {
            index,
            parent: manifest.parent,
            actor: manifest.actor,
            transaction: manifest.transaction,
        },
    )?;
    if manifest.reservations != expected.reservations
        || manifest.products.keys().any(|k| {
            !matches!(k, Product::Feedback | Product::Matrix) && !expected.products.contains_key(k)
        })
    {
        return Err("selected result and products do not agree".into());
    }
    for (kind, expected) in expected.products {
        let agrees = match kind {
            Product::Selection => selected == expected,
            Product::Evidence => bytes == expected,
            _ => branch.product(root, kind)? == expected,
        };
        if !agrees {
            return Err("mixed or altered products in selected generation".into());
        }
    }
    Ok(capture)
}

/// A public view is constructed from a small allow list. It has neither digests that can
/// be used as private lookup keys nor generated text, observations, positions or actor IDs.
pub fn public_view(capture: &Capture) -> Result<Vec<u8>, String> {
    encode(&serde_json::json!({
        "version": 1, "outcome": capture.input.draft.outcome,
        "feasible": capture.report.feasible, "steps": capture.report.steps,
    }))
}

pub fn transaction(
    actor: Digest,
    parent: Option<Digest>,
    capture: &Capture,
    index: usize,
) -> Result<Digest, String> {
    Ok(digest(&encode(&(
        actor,
        parent,
        &capture.report.ticket,
        index,
        digest(&encode(capture)?),
    ))?))
}
