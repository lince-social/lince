use super::super::{Button, studio::Action};
use super::{Edit as E, FileAction as F, Method, remote::Operation as O};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look::{self, field, field_text as get, wrap_row};
use std::sync::Arc;

fn command(
    w: &mut World,
    parent: NodeIdx,
    send: &Button,
    label: &str,
    read: impl Fn(&World) -> E + 'static,
) {
    send(
        w,
        parent,
        label,
        Box::new(move |w| Action::Control(read(w))),
    );
}
fn row(
    w: &mut World,
    p: NodeIdx,
    send: &Button,
    buttons: impl IntoIterator<Item = (&'static str, E)>,
) {
    let r = wrap_row(w, p);
    for (title, e) in buttons {
        command(w, r, send, title, move |_| e.clone());
    }
}
fn note(w: &mut World, p: NodeIdx, text: &str) {
    look::paragraph(w, p, look::SMALL, look::MUTED, text);
}

pub(in crate::driver::geist) fn build(
    w: &mut World,
    p: NodeIdx,
    send: &Button,
    source: Signal<Arc<str>>,
) {
    row(
        w,
        p,
        send,
        [
            ("Hinge simulator", E::Hinge),
            ("Floating board", E::Board),
            ("Browse channels", E::Channels),
            ("Show mapping", E::Contract),
            ("Check compatibility", E::Compatibility),
        ],
    );
    let rule = field(w, p, "Rule or equations", "x0", 65536);
    let r = wrap_row(w, p);
    command(w, r, send, "Compile rule", move |w| E::Rule(get(w, rule)));
    command(w, r, send, "Example controller", |_| E::ExampleRule);
    look::button(w, r, "Edit current rule", move |w| {
        if let Some(text) = w.peek(source)
            && !text.is_empty()
        {
            w.set_field_text(rule, &text);
        }
    });
    command(w, r, send, "Rule help", |_| E::Syntax);
    row(
        w,
        p,
        send,
        [
            ("Preview controller", E::Preview),
            ("Compare controller", E::Compare),
            ("Replay controller", E::Replay),
            ("Release controller", E::Stop),
        ],
    );
    row(
        w,
        p,
        send,
        [
            ("Keep controller", E::Keep),
            ("Reopen controller", E::Reopen),
            ("Load for this feature", E::Attached),
            ("Undo controller", E::Undo),
            ("Load study model", E::KeptStudy),
        ],
    );
    row(
        w,
        p,
        send,
        [
            ("Inspect model", E::Inspect),
            ("Profile controller", E::Profile),
            ("Pin model", E::Copy),
            ("Swap with pinned", E::Swap),
            ("Save session", E::Save),
            ("Restore session", E::Restore),
        ],
    );
    note(
        w,
        p,
        "Preview makes one proposal on a copy. Compare runs a simulation against ordinary behavior. Keep records the reviewed controller for this feature. Save session retains the private dataset and optimizer. Changing features or remapping starts a fresh dataset.",
    );

    look::label(
        w,
        p,
        look::BODY,
        look::INK,
        "Connect observations to actions",
    );
    note(
        w,
        p,
        "Use zero-based indices or names in model order. A sense can also be time, =1 for a constant, or ?0 for availability. A dash as the action gives a prediction. Browse channels again to turn the page.",
    );
    let senses = field(w, p, "Sense indices", "0,1", 65536);
    let actions = field(w, p, "Action indices", "0", 65536);
    let period = field(w, p, "Decision interval (ms)", "20", 12);
    let hold = field(w, p, "Influence lifetime (ms)", "20", 12);
    let r = wrap_row(w, p);
    for (title, strict, gate) in [
        ("Map channels", false, false),
        ("Map strict limits", true, false),
        ("Map with gate", false, true),
    ] {
        command(w, r, send, title, move |w| E::Map {
            inputs: get(w, senses),
            actions: get(w, actions),
            period: get(w, period),
            hold: get(w, hold),
            strict,
            gate,
        });
    }
    note(
        w,
        p,
        "Map channels clamps real values, rounds integers and thresholds Boolean values at 0.5. Strict limits refuse invalid commands. A final gate output applies above zero, passes at zero and releases below zero. Use binding JSON for scaling, offsets, wrapping, narrower limits and class decoding.",
    );
    let binding = field(w, p, "Advanced binding JSON", "", 65536);
    command(w, p, send, "Apply binding", move |w| {
        E::Bind(get(w, binding))
    });

    look::label(w, p, look::BODY, look::INK, "Demonstrate and train");
    let episode = field(w, p, "Episode number", "1", 20);
    let input = field(w, p, "Training input in model order", "0.3,0", 65536);
    let target = field(w, p, "Training target in model order", "-0.5", 65536);
    let r = wrap_row(w, p);
    command(w, r, send, "Add example", move |w| {
        E::Add(get(w, episode), get(w, input), get(w, target))
    });
    command(w, r, send, "Label current reading", move |w| {
        E::Observe(get(w, episode), get(w, target))
    });
    command(w, r, send, "Drive one interval", move |w| {
        E::Manual(get(w, episode), get(w, target))
    });
    command(w, r, send, "Reset manual run", |_| E::ResetManual);
    row(
        w,
        p,
        send,
        [
            ("Import demonstrations", E::ImportDemos),
            ("Record teacher", E::Record(false)),
            ("Relabel with model", E::Relabel),
            ("Clear examples", E::Clear),
        ],
    );
    note(
        w,
        p,
        "Use the same episode for a continuous take. Record teacher replaces the examples with a batch of simulated episodes. Fit examples trains a new policy. Fine-tune starts from the current dense network. Score improves as tracking error and control effort fall.",
    );
    let page = field(w, p, "Example page", "1", 8);
    let r = wrap_row(w, p);
    command(w, r, send, "Review examples", move |w| {
        E::Examples(get(w, page))
    });
    command(w, r, send, "Remove last example", |_| E::RemoveLast);
    look::label(w, p, look::BODY, look::INK, "Configure the learner");
    let widths = field(w, p, "Hidden layer widths (blank for linear)", "32,32", 128);
    let batch = field(w, p, "Examples per batch", "128", 5);
    let epochs = field(w, p, "Epoch limit", "20", 5);
    let rate = field(w, p, "Learning rate", "0.001", 24);
    let episodes = field(w, p, "Rollouts per split", "4", 5);
    let population = field(w, p, "Search population (even)", "16", 5);
    let seed = field(w, p, "Training seed", "7", 20);
    let r = wrap_row(w, p);
    for (label, classifier) in [("Set regression", false), ("Set classification", true)] {
        command(w, r, send, label, move |w| E::Settings {
            widths: get(w, widths),
            batch: get(w, batch),
            epochs: get(w, epochs),
            rate: get(w, rate),
            episodes: get(w, episodes),
            population: get(w, population),
            seed: get(w, seed),
            classifier,
        });
    }
    let index = field(w, p, "Scored observation index", "0", 6);
    let target = field(w, p, "Desired observation value", "0", 24);
    let horizon = field(w, p, "Decisions per rollout", "100", 6);
    let effort = field(w, p, "Control effort weight", "0.001", 24);
    let r = wrap_row(w, p);
    command(w, r, send, "Set simulation goal", move |w| E::Target {
        index: get(w, index),
        target: get(w, target),
        horizon: get(w, horizon),
        effort: get(w, effort),
    });
    command(w, r, send, "Estimate search cost", |_| E::Budget);
    note(
        w,
        p,
        "Set regression or classification to apply the fields above. The JSON controls below can also supply advanced settings, episode assignments and masks.",
    );
    let settings = field(
        w,
        p,
        "Training settings JSON",
        r#"{"epochs":20,"hidden":[32,32],"batch":128,"learning_rate":0.001,"episodes":4,"population":16,"seed":7}"#,
        65536,
    );
    let goal = field(
        w,
        p,
        "Simulation objective JSON",
        r#"{"port":0,"target":0,"effort":0.001,"terminal":1,"horizon":100,"jitter":0.15}"#,
        4096,
    );
    let r = wrap_row(w, p);
    command(w, r, send, "Apply training settings", move |w| {
        E::Configure(get(w, settings))
    });
    command(w, r, send, "Apply objective", move |w| {
        E::Goal(get(w, goal))
    });
    command(w, r, send, "Inspect split and cost", |_| E::Partitions);
    look::label(w, p, look::BODY, look::INK, "Train and evaluate");
    for (method, titles) in [
        (
            Method::Demonstrations,
            ["Fit one epoch", "Fit examples", "Fine-tune examples"],
        ),
        (
            Method::Reward,
            ["Search one epoch", "Optimize reward", "Tune reward"],
        ),
    ] {
        let r = wrap_row(w, p);
        for (i, title) in titles.into_iter().enumerate() {
            command(w, r, send, title, move |_| E::Train {
                method,
                one: i == 0,
                warm: i == 2,
            });
        }
    }
    let r = wrap_row(w, p);
    look::button(w, r, "Pause training", |w| {
        if let Some(c) = w.ext::<super::super::Control>()
            && let Some(job) = c.0.borrow().as_ref()
        {
            job.provider.send_replace(true);
        }
    });
    command(w, r, send, "Next epoch", |_| E::Resume(true));
    command(w, r, send, "Resume training", |_| E::Resume(false));
    command(w, r, send, "Learning curve", |_| E::History);
    command(w, r, send, "Assess examples", |_| E::Assess);
    note(
        w,
        p,
        "Apply settings before training. Omitted fields use defaults. Set loss to CrossEntropy for class probabilities. Masks and episode splits can be supplied with the settings. Pause completes the current epoch. Cancel Geist discards work in progress.",
    );
    look::label(w, p, look::BODY, look::INK, "Predict dynamics");
    note(
        w,
        p,
        "Record transitions saves the teacher and its mapping and replaces examples with state and applied action → next state. Fit examples, then use learned dynamics. A predictive model can also come from a file.",
    );
    let levels = field(w, p, "Ordinary action values in owner order", "0", 65536);
    note(
        w,
        p,
        "For a Workspace feature, use its initial selection and start measurements. After each decision interval, offer the same feature again from its Workspace controls. Record the action levels actually applied over that interval. Each episode starts from the initial selection. You can also import examples with the full state followed by the applied levels as input and the next state as target.",
    );
    let applied = field(w, p, "Applied action values in owner order", "", 65536);
    let r = wrap_row(w, p);
    command(w, r, send, "Start measurements", move |w| {
        E::BeginMeasurements(get(w, levels))
    });
    command(w, r, send, "Record measured step", move |w| {
        E::MeasureStep(get(w, episode), get(w, applied))
    });
    let r = wrap_row(w, p);
    command(w, r, send, "Record transitions", |_| E::Record(true));
    command(w, r, send, "Use learned dynamics", |_| E::Forecast);
    command(w, r, send, "Discard predictor", |_| E::CancelPrediction);
    command(w, r, send, "Use model as simulator", move |w| {
        E::BuildWorld(get(w, levels))
    });

    look::label(
        w,
        p,
        look::BODY,
        look::INK,
        "Local files and model composition",
    );
    note(
        w,
        p,
        "Use a full path. Exports create a new file. A policy contains only the model. A package includes the selected feature, mapping, notes and mapped preview readings. Presence checks omit the reading itself. Chain feeds the current result into a file policy. Parallel shares the inputs. Switch uses a pinned selector, choosing the current model above zero.",
    );
    let path = field(w, p, "Import or export path", "", 4096);
    let examples = field(w, p, "Optional ONNX examples JSON", "", 65536);
    for items in [
        &[
            ("Import policy", F::ReadPolicy),
            ("Import package", F::ReadPackage),
            ("Import ONNX", F::Onnx),
            ("Import study artifact", F::Legacy),
        ][..],
        &[
            ("Import examples", F::ReadRows),
            ("Import feature", F::ReadSnapshot),
            ("Import world", F::ReadWorld),
            ("Import mapping", F::ReadBinding),
        ],
        &[
            ("Chain policy", F::Chain),
            ("Parallel policies", F::Parallel),
            ("Switch policies", F::Switch),
        ],
        &[
            ("Export policy", F::ExportPolicy),
            ("Export package", F::ExportPackage),
            ("Export examples", F::ExportRows),
            ("Export feature", F::ExportSnapshot),
        ],
        &[
            ("Export mapping", F::ExportBinding),
            ("Export world", F::ExportWorld),
            ("Export trace", F::ExportTrace),
            ("Export curve", F::ExportHistory),
        ],
    ] {
        let r = wrap_row(w, p);
        for &(title, op) in items {
            command(w, r, send, title, move |w| {
                E::File(op, get(w, path), get(w, examples))
            });
        }
    }
    let r = wrap_row(w, p);
    command(w, r, send, "Export decision request", move |w| {
        E::Request(get(w, path))
    });
    command(w, r, send, "Review decision file", move |w| {
        E::Reply(get(w, path))
    });
    look::label(w, p, look::BODY, look::INK, "External models and training");
    note(
        w,
        p,
        "Only these buttons contact the chosen local service. Preview sends one mapped input. Demonstrate sends one simulated episode. Label sends all input rows without targets. Train sends training rows, masks and settings. Holdout rows stay local during training.",
    );
    let path = field(w, p, "External trainer or model socket", "", 4096);
    let r = wrap_row(w, p);
    for (title, op) in [
        ("Preview external", O::Decide),
        ("Demonstrate externally", O::Demonstrate),
        ("Label externally", O::Label),
        ("Train externally", O::Fit),
    ] {
        command(w, r, send, title, move |w| E::Service(op, get(w, path)));
    }
    note(
        w,
        p,
        "After Preview external, save the mapping with its reviewed example. This replaces the saved controller for this feature. You can undo it. The service address stays private to each run.",
    );
    command(w, p, send, "Keep external mapping", |_| E::KeepService);
    note(
        w,
        p,
        "Ask Fiote sends the instruction, mapped values, output width and available skill names to the conversation provider once. It can call the current or pinned model locally, propose values, pass or release. Review the proposal locally.",
    );
    let person = field(w, p, "Controller person UID", "", 128);
    let thread = field(w, p, "Controller conversation UID", "", 128);
    let brief = field(w, p, "Decision instruction", "", 2048);
    command(w, p, send, "Ask Fiote for a decision", move |w| {
        E::Fiote(get(w, person), get(w, thread), get(w, brief))
    });
    note(
        w,
        p,
        "After reviewing a service, file or Fiote proposal, you can teach it to a local model. This records the proposal in the selected episode and leaves the feature unchanged.",
    );
    command(w, p, send, "Teach from this proposal", move |w| {
        E::TeachReply(get(w, episode))
    });
}
