//! The panel and Fiote both submit ordinary Site operations. A layout stays
//! private through feedback, manual geometry edits and further refinement.
use super::*;
use lince_content::{rows::NodeKind, style::{Dir, Visual}};
use project::{Generation, GenerationPreview};

#[derive(Clone, Copy)]
struct Fields {
    prompt: NodeIdx,
    seed: NodeIdx,
    bounds: NodeIdx,
    assets: NodeIdx,
    previous: NodeIdx,
    recipe: NodeIdx,
}

fn lines(w: &World, field: NodeIdx) -> String {
    look::field_text(w, field).replace("\\n", "\n")
}

impl Fields {
    fn read(self, w: &World) -> Result<Generation, String> {
        let prior = lines(w, self.previous);
        Ok(Generation {
            prompt: filled(w, self.prompt)?,
            seed: number(w, self.seed)?,
            bounds_m: serde_json::from_value(parse(w, self.bounds)?)
                .map_err(|_| "Enter the lower and upper corners as two triples.")?,
            assets: filled(w, self.assets)?.split_whitespace().map(str::to_owned).collect(),
            previous_recipe: (!prior.trim().is_empty()).then_some(prior),
            recipe: None,
            guard: None,
        })
    }

    fn reuse(self, w: &mut World, r: &Review) -> Result<(), String> {
        let previous = r.sent.input.as_ref().and_then(|q| q["steps"].as_array())
            .and_then(|steps| steps.iter().rev().find_map(|step| {
                let g = &step["operation"]["Generate"]["request"];
                g["recipe"].as_str().map(|text| (g, text))
            })).ok_or("Choose a trial with a placed recipe, or enter the earlier recipe.")?;
        let (request, text) = previous;
        let g: Generation = serde_json::from_value(request.clone()).map_err(|e| e.to_string())?;
        w.set_field_text(self.prompt, &g.prompt);
        w.set_field_text(self.seed, &g.seed.to_string());
        put(w, self.bounds, &json!(g.bounds_m));
        w.set_field_text(self.assets, &g.assets.into_iter().collect::<Vec<_>>().join(" "));
        for field in [self.previous, self.recipe] {
            w.set_field_text(field, &text.replace('\n', "\\n"));
        }
        Ok(())
    }
}

fn proposal(r: &Review, mut request: Generation, recipe: String) -> Result<Generation, String> {
    let receipt = r.receipt().ok_or("Review the region first.")?;
    let offered = &receipt["outcome"]["Generated"];
    let input = r.sent.input.as_ref().and_then(|q| q["steps"].as_array())
        .and_then(|steps| steps.iter().find(|step| step["id"] == receipt["step"]))
        .and_then(|step| step.pointer("/operation/Generate/request"))
        .ok_or("Review the region before adding a recipe.")?;
    let original: Generation = serde_json::from_value(input.clone()).map_err(|e| e.to_string())?;
    if !offered["recipe"].is_null() || json!(original) != json!(request) {
        return Err("The selection or request changed. Review the region again.".into());
    }
    request.guard = Some(serde_json::from_value(offered["guard"].clone())
        .map_err(|_| "Review the region to refresh the placement guard.")?);
    request.recipe = Some(recipe);
    Ok(request)
}

pub(super) fn form(w: &mut World, p: NodeIdx, s: Site) {
    note(w, p, "Start a private project or open a branch. Review the region before placing anything. Use your own recipe or paste a suggestion. These controls never contact a provider.");
    let fields = Fields {
        prompt: input(w, p, "Placement request", "Place a bench near the path"),
        seed: input(w, p, "Placement seed", "23"),
        bounds: input(w, p, "Lower and upper corners in metres · east, north, elevation",
            "[[0,0,0],[12,8,4]]"),
        assets: input(w, p, "Allowed assets separated by spaces", "bench"),
        previous: input(w, p, "Earlier recipe for refinement, otherwise blank", ""),
        recipe: input(w, p, "Proposed recipe", "place bench as seat size 1.8 0.5 0.6 at 5 3"),
    };
    note(w, p, "Use width, height and depth in metres. Place from the southwest floor corner at east and north coordinates, near a landmark, against a side or on another key. Separate placements with \\n.");
    let row = look::wrap_row(w, p);
    s.button(w, row, "Reuse placed recipe", move |w| {
        let current = s.current(w)?;
        fields.reuse(w, &current)
    });
    s.button(w, row, "Review region", move |w| {
        let request = fields.read(w)?;
        s.add(w, json!({"Generate":{"request":request}}))
    });
    s.button(w, row, "Preview placements", move |w| {
        let r = s.current(w)?;
        if w.peek(s.e.generation) != Some(r.sent.generation) {
            return Err("Review the region again after the current trial.".into());
        }
        let request = proposal(&r, fields.read(w)?, lines(w, fields.recipe))?;
        s.add(w, json!({"Generate":{"request":request}}))
    });
    note(w, p, "Select an estimated footprint to edit it under Parts and placement. For another pass, reuse the placed recipe and review the region again. Keep the same placement keys.");
}

struct Plan {
    node: NodeIdx,
    scale: f64,
    north_m: f64,
}

impl Plan {
    fn new(w: &mut World, p: NodeIdx, [east, _, north]: [f64; 3]) -> Self {
        let scale = (248. / east).min(160. / north);
        let node = w.node(p, NodeKind::Box, LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default().fixed((east * scale) as f32, (north * scale) as f32).clip()
        }, Visual { border: 1., border_colour: look::TRACK, fill: look::SURFACE, ..Visual::NONE });
        w.part_key(node, "geist-site-placement-preview");
        Self { node, scale, north_m: north }
    }

    fn footprint(&self, w: &mut World, [[e, _, n], [width, _, depth]]: [[f64; 3]; 2], colour: u32) -> NodeIdx {
        let px = |x: f64| (x * self.scale) as f32;
        w.node(self.node, NodeKind::Box, LayoutStyle {
            free_pos: [px(e - width * 0.5), px(self.north_m - n - depth * 0.5)],
            ..LayoutStyle::default().fixed(px(width).max(2.), px(depth).max(2.))
        }, Visual { border: 1., border_colour: colour, fill: look::faded(colour, 64), ..Visual::NONE })
    }
}

pub(super) fn summary(w: &mut World, p: NodeIdx, s: Site, r: &Review, proposal: &Value) {
    let Ok(view) = serde_json::from_value::<GenerationPreview>(proposal.clone()) else { return };
    let label = if view.recipe.is_some() { "Estimated geometry" } else { "Placement region" };
    note(w, p, &format!(
        "{label} · ready for review in {:.1} ms · north ↑ · {:.2} by {:.2} m · seed {}",
        r.ready.as_secs_f64() * 1000., view.size_m[0], view.size_m[2], view.seed));
    let plan = Plan::new(w, p, view.size_m);
    for (name, shape) in &view.landmarks_m {
        let hidden = view.occluded.contains(name);
        let state = if hidden { " · last seen, now occluded" } else { "" };
        plan.footprint(w, *shape, if hidden { look::WARNING } else { look::INK });
        note(w, p, &format!("{name} · east {:.2} m · north {:.2} m{state}", shape[0][0], shape[0][2]));
    }
    if view.recipe.is_none() {
        note(w, p, "Region ready. No objects were added.");
        return;
    }
    let lower = view.lower_m;
    let Ok(world) = r.world() else { return };
    note(w, p, "Highlighted footprints are editable estimates. Dimensions and physical behavior still need verification.");
    let row = look::wrap_row(w, p);
    for (key, id) in view.handles {
        let Ok(part) = lookup(&world["parts"], id) else { continue };
        let triple = |field: &str| serde_json::from_value::<[f64; 3]>(part[field].clone());
        let (Ok(at), Ok(size)) = (triple("centre_m"), triple("extent_m")) else { continue };
        let centre = [0, 2, 1].map(|i| at[i] - lower[i]);
        let extents = [0, 2, 1].map(|i| size[i]);
        let item = plan.footprint(w, [centre, extents], look::ACCENT);
        let suffix = if view.preserved.contains(&id) { " · retained edits" } else { "" };
        let title = format!("{key} · {:.2} × {:.2} × {:.2} m{suffix}", extents[0], extents[1], extents[2]);
        let select = move |w: &mut World| { w.set_field_text(s.part, &id.to_string()); };
        look::make_button(w, item, Some(Arc::from(title.as_str())), select);
        look::button(w, row, &title, select);
    }
}

#[cfg(all(test, target_os = "linux", any(debug_assertions, feature = "placement-test")))]
mod journey;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_editor_uses_the_reviewed_region_on_the_original_project() {
        let g = Generation {
            prompt: "A garden seat".into(),
            seed: 23,
            bounds_m: [[30., 20., 1.], [42., 28., 5.]],
            assets: BTreeSet::from(["bench".into()]),
            previous_recipe: None,
            recipe: None,
            guard: None,
        };
        let op = project::Operation::Generate { request: Box::new(g.clone()) };
        let request = project::Request::new(project::World::empty("garden", "local", 1), vec![op]);
        let mut input = json!(request);
        let sent = Arc::new(Sent {
            started: std::time::Instant::now(),
            branch: "garden".into(),
            generation: 1,
            input: Some(input.clone()),
        });
        let reply = Arc::new(json!({"state":project::execute(request, || false).unwrap()}));
        let review = Review { sent, reply, ready: std::time::Duration::ZERO };
        let text = "place bench as seat size 1.8 0.5 0.6 at 5 3";
        let mut changed = g.clone();
        changed.seed += 1;
        assert!(proposal(&review, changed, text.into()).is_err());
        let accepted = proposal(&review, g, text.into()).unwrap();
        append(&mut input, json!({"Generate":{"request":accepted}})).unwrap();
        let placed = project::execute(serde_json::from_value(input).unwrap(), || false).unwrap();
        let project::Outcome::Generated(view) = &placed.receipts[1].outcome else { panic!() };
        assert_eq!(view.lower_m, [30., 20., 1.]);
        assert_eq!(placed.world.parts[&view.handles["seat"]].centre_m, [35., 23., 1.25]);
        assert_eq!(view.seed, 23);
    }
}
