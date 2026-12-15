//! The site preview is a bounded, local rendering of a complete authorized
//! selection. It carries no document handle and cannot be used for adoption.
use super::{MINT, SIZE, Scene, cube};
use lince_journal::model::query::{ProjectionIdentity, Server};
use lince_laboratory::geist::{Digest, site::{context::SceneCapture, survey::to_site}};
use lince_wire::scale::ScaleView;
use std::sync::Arc;

#[derive(PartialEq)]
struct Key {
    projection: ProjectionIdentity,
    task: Digest,
    members: Digest,
    dimensions: [f64; 3],
}

#[derive(Default)]
pub(crate) struct Preview {
    last: Option<(Key, Arc<ScaleView>)>,
    hits: u64,
}

impl Preview {
    pub(crate) fn hits(&self) -> u64 {
        self.hits
    }

    pub(crate) fn show(
        &mut self,
        server: &Server,
        principal: &str,
        task: Digest,
        capture: &SceneCapture,
        dimensions: [f64; 3],
    ) -> Result<Arc<ScaleView>, String> {
        // Check the live grant before the cache. Never show a formerly
        // authorized image after a change, even when the bounds match.
        let page = &capture.page;
        let members = &capture.read.members;
        if !(1..=256).contains(&members.len())
            || page.total != members.len() as u64
            || page.next.is_some()
            || page.omitted != 0
            || !dimensions.iter().all(|v| (1e-9..=1e7).contains(v))
            || !capture.current(server, principal, task)
        {
            self.last = None;
            return Err("Select a complete, current region of 1 to 256 occurrences.".into());
        }
        let key = Key {
            projection: server.projection_identity(principal).ok_or("Selection unavailable")?,
            task,
            members: capture.read.revision(),
            dimensions,
        };
        if let Some((old, image)) = &self.last
            && old == &key
        {
            self.hits = self.hits().saturating_add(1);
            return Ok(Arc::clone(image));
        }
        self.last = None;
        let mut scene = Scene::default();
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for (id, revision) in members {
            let item = server.item(principal, id).map_err(|_| "Selection unavailable")?
                .filter(|item| item.revision() == *revision)
                .ok_or("Stale selection")?;
            let at = to_site(item.placed.ok_or("Location unavailable")?.at, [0.; 3]);
            for i in 0..3 {
                if !at[i].is_finite() || at[i].abs() > 1e10 {
                    return Err("Location outside preview range".into());
                }
                lo[i] = lo[i].min(at[i] - dimensions[i] * 0.5);
                hi[i] = hi[i].max(at[i] + dimensions[i] * 0.5);
            }
            scene.add(cube(), at, dimensions.map(|n| n as f32), MINT);
        }
        let mid: [f64; 3] = std::array::from_fn(|i| (lo[i] + hi[i]) * 0.5);
        let span = (hi[0]-lo[0]).hypot(hi[1]-lo[1]).hypot(hi[2]-lo[2]).max(0.1);
        let eye = [mid[0]+0.7*span, mid[1]-1.05*span, mid[2]+span];
        let image = scene.view(SIZE, eye, mid, 0.78);
        self.last = Some((key, Arc::clone(&image)));
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_journal::model::query::{Bounds, Fields, Grant, Source};
    use lince_laboratory::geist::site::context::{Host, Question};

    #[test]
    fn cached_region_rechecks_the_live_projection_and_complete_read() {
        let doc = lince_scene::doc::grid(10_000, 16);
        let mut server = Server::new(1.);
        let grant = Grant::new([Source::Local], Fields::ALL);
        server.grant(&doc, "private", grant);
        let task = [7; 32];
        let question = Question {
            task, objectives: "Preview the selected placements", tools: &[], images: &[],
            cap: 32_768, token_limit: 33_024, reply_tokens: 256,
        };
        let mut capture = Host::new("private").capture(
            &server, &doc,
            Bounds { min: [0.; 3], max: [3.5, 0., 3.5] },
            1, question, |b| Some(b.len()),
        ).unwrap();
        let mut cache = Preview::default();
        let mut show = |server: &Server, who: &str, task, capture: &SceneCapture, size| {
            cache.show(server, who, task, capture, [size; 3])
        };
        let first = show(&server, "private", task, &capture, 0.3).unwrap();
        assert_eq!(first.instances.len(), 64);
        assert!(Arc::ptr_eq(&first, &show(&server, "private", task, &capture, 0.3).unwrap()));
        assert!(!Arc::ptr_eq(&first, &show(&server, "private", task, &capture, 0.2).unwrap()));
        assert!(show(&server, "other", task, &capture, 0.2).is_err());
        assert!(show(&server, "private", [8; 32], &capture, 0.2).is_err());
        assert!(show(&server.clone(), "private", task, &capture, 0.2).is_err());
        capture.page.omitted = 1;
        assert!(show(&server, "private", task, &capture, 0.2).is_err());
        capture.page.omitted = 0;
        show(&server, "private", task, &capture, 0.2).unwrap();
        server.revoke("private");
        assert!(show(&server, "private", task, &capture, 0.2).is_err());
        assert_eq!(cache.hits(), 1);
        assert!(cache.last.is_none());
    }
}
