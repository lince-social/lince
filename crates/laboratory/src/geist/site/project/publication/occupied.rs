//! A room and its imported stock are one application of the chosen plan.
//! The scene journal decides adoption. A private household replay is pinned
//! to that very decision and cannot be exchanged between similar plans.
use super::{Branch, Chunks, Digest, DocOp, Manifest, ModelStore, NativeReview, Product,
            Reply, Request, Storage, Verified, digest, encode};
use super::super::{Geometry, Operation, Part, StockRef, World};
use crate::geist::{
    archive, scenarios::Household, site::{Study, stock::Boundary},
    worker::{Capture, Evidence, Subject},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Occupied {
    version: u32,
    extents_m: BTreeMap<u64,[f64;3]>,
    capture: Capture,
}

fn evidence(capture:&Capture) -> Result<(&Study,&Household),String> {
    capture.report.verify_origin()?;
    let (Subject::Household(study), Evidence::Household(house)) =
        (&capture.input.subject,&capture.report.evidence) else {
            return Err("Select the occupied result of a registered site study".into());
        };
    if capture.report.ticket != capture.input.ticket
        || capture.input.subject.resolve(capture.input.draft.clone())?.id()? != capture.input.ticket.task
        || !capture.report.feasible || !house.feasible {
        return Err("Occupied experiment is incomplete or has changed".into());
    }
    Ok((study,house))
}

impl Request {
    /// Reuse the specialized solver's actual stock import, including its
    /// expiry, custody and mass evidence. Bounds are explicit author-side
    /// display proxies. They are never used as observations of the furniture.
    pub fn occupied(owner: impl Into<String>, room: &Capture,
                    extents_m:&BTreeMap<u64,[f64;3]>) -> Result<Self,String> {
        let (study,house) = evidence(room)?;
        let plan = house.site.alternatives.get(house.index).ok_or("Missing site choice")?;
        let import = house.ledger.postings().last().ok_or("Missing imported furnishings")?;
        if !matches!(import.change.boundary,Boundary::Import{..})
            || extents_m.len()!=house.inventory.len()
            || house.ledger.postings().len()!=plan.ledger.postings().len()+1
            || !house.ledger.postings().starts_with(plan.ledger.postings()) {
            return Err("Keep the complete measured plan and one matching shipment".into());
        }
        let mut edit = Geometry::default();
        for item in &house.inventory {
            let size=*extents_m.get(&item.lot).ok_or("Supply a display size for each imported lot")?;
            if !size.iter().all(|q| (1e-9..=1e7).contains(q)) {
                return Err("Invalid furnishing dimensions".into());
            }
            let lot=house.ledger.lot(item.lot).ok_or("Missing furnishing stock")?;
            if lot.name != item.name || lot.mass()? != item.grams {
                return Err("Furnishing disagrees with stock".into());
            }
            let mut part=Part::proxy(item.lot,&item.name,item.at_m,size);
            part.stock=Some(StockRef { lot:item.lot,location:lot.at });
            edit.put.push(part);
        }
        Ok(Self::new(World::surveyed(owner,study)?,vec![
            Operation::Build { study:Box::new(study.clone()),
                select:Some(digest(&(house.site.source,plan))?) },
            Operation::Reserve {
                expected:plan.ledger.revision(), at_s:import.at_s, change:import.change.clone(),
            },
            Operation::Post {
                expected:None, at_s:import.at_s, change:import.change.clone(), edit,
            },
            Operation::Audit,
        ]))
    }
}

pub struct OccupiedReview {
    review: NativeReview,
    survey: Digest,
}

impl OccupiedReview {
    pub fn operations(&self) -> &[DocOp] {
        self.review.operations()
    }

    pub fn operations_digest(&self) -> Digest {
        self.review.operations_digest()
    }

    /// The guard covers the exact replay bytes independently of the future
    /// journal ticket. A changed visit must invalidate even identical poses.
    pub fn replay_digest(&self) -> Digest {
        *blake3::hash(&self.review.proposal.products[&Product::Binding]).as_bytes()
    }

    /// The current source and publication grant are independent inputs.
    /// A successful private preview confers neither.
    pub fn keep<S:Storage,C:Chunks>(
        &self, branch:&mut Branch<'_>, store:&mut ModelStore<S,C>, live:&Study,
        validate:impl FnOnce(&Manifest,&[DocOp])->Result<(),String>,
    ) -> Result<Digest,String> {
        self.review.keep(branch,store,|manifest,ops| {
            if digest(live)? != self.survey {
                return Err("Survey, grant or reserved stem changed after rehearsal".into());
            }
            validate(manifest,ops)
        })
    }
}

fn match_site(reply:&Reply, room:&Capture, bounds:&BTreeMap<u64,[f64;3]>)
    -> Result<Request,String> {
    let request=Request::occupied(&reply.world.owner,room,bounds)?;
    let (_,house)=evidence(room)?;
    if reply.source!=digest(&request)? || reply.world.ledger.as_ref()!=Some(&house.ledger)
        || !reply.world.reservations.is_empty() {
        return Err("Occupancy, material postings and project revision must match".into());
    }
    for item in &house.inventory {
        let part=reply.world.parts.get(&item.lot).ok_or("Missing installed furnishing")?;
        if part.stock.map(|s|s.lot)!=Some(item.lot) || part.centre_m!=item.at_m
            || part.extent_m!=bounds[&item.lot] {
            return Err("Furnishing occurrence has been substituted".into());
        }
    }
    Ok(request)
}

impl Verified {
    /// Seal the occupied replay into the same immutable manifest as the
    /// generated placements, project receipts, ledger and inverse source.
    pub fn review_occupied<S:Storage,C:Chunks>(
        &self, branch:&Branch<'_>, store:&ModelStore<S,C>, actor:Digest, transaction:Digest,
        room:&Capture, extents_m:&BTreeMap<u64,[f64;3]>,
    ) -> Result<OccupiedReview,String> {
        let candidate=self.candidate();
        let request=match_site(&candidate.reply,room,extents_m)?;
        if digest(&candidate.input)? != digest(&request)? {
            return Err("Review the exact project that was rehearsed".into());
        }
        let (survey,_) = evidence(room)?;
        room.prepare(&room.input.subject,archive::Selection {
            index:0, parent:None, actor, transaction,
        })?;
        let mut review=self.review(branch,store,None,actor,transaction)?;
        // Durations from the worker are observations of this dispatch only.
        // Exclude them from the durable decision and its approval digest.
        let mut capture=room.clone();
        capture.elapsed_ms=0;
        let saved=Occupied {version:1,extents_m:extents_m.clone(),capture};
        review.proposal.products.insert(Product::Binding,encode(&saved)?);
        Ok(OccupiedReview {review,survey:digest(survey)?})
    }
}

impl Reply {
    /// Reopen a single journal decision. A caller chooses between this
    /// owner-only replay and the separately constructed limited public view.
    pub fn load_occupied(branch:&Branch<'_>,head:Digest) -> Result<(Self,Capture),String> {
        let reply=Self::load(branch,head)?;
        let bytes=branch.product(head,Product::Binding)?;
        let mut saved:Occupied=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
        if saved.version!=1 || encode(&saved)?!=bytes {
            return Err("Unknown or noncanonical occupied branch".into());
        }
        saved.capture.report.pin()?;
        let input=match_site(&reply,&saved.capture,&saved.extents_m)?;
        reply.prepare(&input)?;
        if !saved.capture.replay()? {
            return Err("Reopened visit did not reproduce the selected plan".into());
        }
        Ok((reply,saved.capture))
    }
}
