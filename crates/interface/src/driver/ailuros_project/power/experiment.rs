//! Edit the coupling separately from assembly mates. Inspect a proposed
//! pair before connecting it. Saved references survive device renumbering.
pub(in crate::driver::ailuros_project) mod external;
pub(in crate::driver::ailuros_project) mod native;
pub(crate) use native::coupled_detail;
mod replay;
use super::{Castle, Session, Shared, field, stage};
use lince_ailuros_project::{
    RevisionId,
    coupled::recipe::{self, Binding, Recipe, Stimulus},
    session::revision_of,
};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Clone, Copy)]
struct Fields {
    id: NodeIdx,
    pair: [NodeIdx; 6],
    values: NodeIdx,
    recording: NodeIdx,
    index: NodeIdx,
}

impl Fields {
    fn id(self, w: &World) -> String {
        look::field_text(w, self.id).trim().into()
    }
    fn binding(self, w: &World, s: &Session) -> Result<Binding, String> {
        let [a, b, frame, sign, sample, delay] = self.pair.map(|n| look::field_text(w, n));
        Binding::new(s, &a, &b, &frame, &sign, &sample, &delay)
    }
    fn stimulus(self, w: &World) -> Result<Stimulus, String> {
        Stimulus::parse(
            &look::field_text(w, self.values),
            &look::field_text(w, self.recording),
        )
    }
    fn source(self, w: &World, s: &Session) -> Result<Stimulus, String> {
        let input = self.stimulus(w)?;
        input.input(s)?;
        Ok(input)
    }
}

struct Review {
    attachment: u64,
    generation: u64,
    revision: RevisionId,
    id: String,
    binding: Binding,
    recipe: Recipe,
}

fn revision(s: &Session) -> RevisionId {
    revision_of(s.project(), s.entry(), s.sources())
}

fn save(w: &mut World, shared: &Shared, id: &str, recipe: &Recipe) -> Result<String, String> {
    let path = recipe::path(id)?;
    stage(
        &mut shared.session.borrow_mut(),
        &path,
        recipe.write()?,
        "Coupled experiment",
    )?;
    *shared.work.contents.borrow_mut() =
        super::super::project::staged_contents(&shared.session.borrow());
    shared.changed(w);
    let summary = recipe
        .inspect(&shared.session.borrow())
        .unwrap_or_else(|why| format!("Assembly binding unavailable · {why}"));
    Ok(format!("Staged {path}\n{summary}"))
}

pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = super::super::group(w, body, "Coupled experiment");
    let row = look::wrap_row(w, section);
    let device = field(w, row, "New device key", "", 140.);
    let ports = field(w, row, "Port declarations", "", 420.);
    {
        let v = view.clone();
        look::button(w, row, "Place typed device", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open an assembly project first.");
            };
            let key = look::field_text(w, device);
            let result =
                recipe::place_device(&shared.session.borrow(), &key, &look::field_text(w, ports));
            match result {
                Err(why) => v.say(w, format!("Device refused · {why}")),
                Ok(edit) => super::super::apply_edit(
                    w,
                    &v,
                    &shared,
                    &format!("Place typed device {}", key.trim()),
                    edit,
                ),
            }
        });
    }
    look::paragraph(
        w,
        section,
        look::SMALL,
        look::MUTED,
        "Separate ports with semicolons. For example, supply electrical; case thermal; shaft rotation; speed out V; stop in bool; image out stream rgb. Other terminal domains include translation and hydraulic. Place a device to declare its interface. Choose its model separately.",
    );
    let title = field(w, section, "Coupled name", "machine", 140.);
    let row = look::wrap_row(w, section);
    let pair = [
        ("From device.port", "", 150.),
        ("To device.port", "", 150.),
        ("Common frame", "base", 110.),
        ("Signal sign", "+ ", 54.),
        ("Exchange ns", "0", 100.),
        ("Delay ns", "0", 90.),
    ]
    .map(|(name, val, width)| field(w, row, name, val, width));
    let row = look::wrap_row(w, section);
    let fields = Fields {
        id: title,
        pair,
        values: field(
            w,
            row,
            "Ideal V A · loop Ω · duration s · tolerance J",
            "5 2 0.2 1 0.001",
            230.,
        ),
        recording: field(w, row, "Retained CSV under evidence/", "", 250.),
        index: field(w, row, "Binding number", "1", 90.),
    };
    look::paragraph(
        w,
        section,
        look::SMALL,
        look::MUTED,
        "Open the assembly ports below. Use 0 ns for a physical node or direct wire. Sample first at the next exchange boundary, then apply the delay. A recording supplies time_ns, supply_V, current_A and load_V in place of the ideal values. The loop and tolerance apply to both.",
    );
    let review = Rc::new(RefCell::new(None::<Review>));
    let status = w.signal(None::<(u64, u64, Arc<str>)>);
    let row = look::wrap_row(w, section);
    for action in [
        "Coupled experiment",
        "Preview binding",
        "Connect ports",
        "Inspect from",
        "Inspect to",
        "Remove binding",
        "Save coupled input",
    ] {
        let (v, r) = (view.clone(), review.clone());
        look::button(w, row, action, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open an assembly project first.");
            };
            let id = fields.id(w);
            if matches!(action, "Preview binding" | "Coupled experiment") {
                r.borrow_mut().take();
            }
            let result = (|| -> Result<String, String> {
                // An error at the other end (or in the sign, clock or
                // recipe) must not prevent inspecting this placement.
                if matches!(action, "Inspect from" | "Inspect to") {
                    let at = if action == "Inspect from" { 0 } else { 1 };
                    let name = look::field_text(w, fields.pair[at]);
                    let end = recipe::Endpoint::lookup(&shared.session.borrow(), &name)?;
                    let (object, line) = end.placement(&shared.session.borrow())?;
                    shared.select(w, Some(object));
                    return Ok(format!(
                        "{line} · placement {} · port {}",
                        end.slot, end.port
                    ));
                }
                let mut recipe = Recipe::read(&shared.session.borrow(), &id)?;
                match action {
                    "Coupled experiment" => {
                        w.set_field_text(fields.values, &recipe.source.numbers());
                        w.set_field_text(
                            fields.recording,
                            recipe.source.recording.as_deref().unwrap_or(""),
                        );
                        recipe.inspect(&shared.session.borrow())
                    }
                    "Preview binding" => {
                        let s = shared.session.borrow();
                        let binding = fields.binding(w, &s)?;
                        recipe.source = fields.source(w, &s)?;
                        let (recipe, preview) = recipe.propose(&s, &binding)?;
                        *r.borrow_mut() = Some(Review {
                            attachment: w.get(v.attached),
                            generation: s.generation().0,
                            revision: revision(&s),
                            id,
                            binding,
                            recipe,
                        });
                        Ok(preview)
                    }
                    "Connect ports" => {
                        let ready = r
                            .borrow_mut()
                            .take()
                            .ok_or("Preview both ends of this connection first.")?;
                        {
                            let s = shared.session.borrow();
                            if ready.id != id
                                || ready.attachment != w.get(v.attached)
                                || ready.generation != s.generation().0
                                || ready.revision != revision(&s)
                                || ready.binding != fields.binding(w, &s)?
                                || ready.recipe.source != fields.source(w, &s)?
                            {
                                return Err(
                                    "The assembly or the proposed binding changed. Preview again."
                                        .into(),
                                );
                            }
                        }
                        save(w, &shared, &id, &ready.recipe)
                    }
                    "Remove binding" => {
                        let number = look::field_text(w, fields.index)
                            .trim()
                            .parse::<usize>()
                            .map_err(|_| "Choose a binding number.")?;
                        if !(1..=recipe.links.len()).contains(&number) {
                            return Err("Choose one of the listed experiment bindings. Assembly mates are edited on the assembly.".into());
                        }
                        recipe.links.remove(number - 1);
                        save(w, &shared, &id, &recipe)
                    }
                    _ => {
                        recipe.source = fields.source(w, &shared.session.borrow())?;
                        save(w, &shared, &id, &recipe)
                    }
                }
            })();
            let message = match result {
                Ok(m) => m,
                Err(why) => format!("Refused · {why}"),
            };
            v.say(
                w,
                message
                    .lines()
                    .next()
                    .unwrap_or("Coupled experiment")
                    .to_owned(),
            );
            let stamp = (w.get(v.attached), shared.session.borrow().generation().0);
            w.set(status, Some((stamp.0, stamp.1, Arc::from(message))));
        });
    }
    let inspector = view.clone();
    look::status(w, section, "Coupled Inspector", move |w| {
        let Some(shared) = inspector.shared(w) else {
            return Arc::from("Open an assembly project first.");
        };
        let _ = w.get(shared.turn);
        match w.get(status) {
            Some((attachment, generation, message))
                if attachment == w.get(inspector.attached)
                    && generation == shared.session.borrow().generation().0 =>
            {
                message
            }
            _ => Arc::from("Open Coupled experiment to list the keyed assembly ports."),
        }
    });
    external::controls(w, section, view, fields);
    replay::controls(w, section, view, fields);
    native::controls(w, section, view);
}
