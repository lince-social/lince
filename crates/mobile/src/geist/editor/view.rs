use bevy::prelude::*;
use lince_mobile_presentation::{controls::row, theme::PAPER};
use nucleus::geist::Change;

use super::{DEFAULT_REQUEST, Editor, Panel, SCOPE, Tab, WindowRoot};
use crate::{
    app::{Intent, button, input, label},
    geist::{catalog, surface},
};

const PER_PAGE: usize = 10;
const CHARS: usize = 3072;

fn control(world: &mut World, parent: Entity, title: &str, command: Editor) {
    button(world, parent, title, Intent::Geist(command));
}

fn group(
    world: &mut World,
    parent: Entity,
    buttons: impl IntoIterator<Item = (&'static str, Editor)>,
) {
    let row = row(world, parent);
    for (title, command) in buttons {
        control(world, row, title, command);
    }
}

fn field(world: &mut World, parent: Entity, key: &str, name: &str, value: &str) {
    input(world, parent, SCOPE, key, name, value, false);
}

fn source(world: &mut World, parent: Entity, key: &str, name: &str, value: &str) {
    input(world, parent, SCOPE, key, name, value, true);
}

fn selected(world: &mut World, parent: Entity) {
    field(world, parent, "binding", "Binding UID", "");
    field(world, parent, "revision", "Revision", "1");
}

fn targets(world: &mut World, parent: Entity, panel: &Panel) {
    label(
        world,
        parent,
        "Choose a screen control to start a rule. Replace the runtime and add slots in the draft to use a model.",
        16.,
    );
    let controls = match surface::controls(world) {
        Ok(controls) => controls,
        Err(error) => {
            label(world, parent, &error, 16.);
            return;
        }
    };
    let start = panel.targets.saturating_mul(PER_PAGE);
    let count = controls.len();
    for target in controls.into_iter().skip(start).take(PER_PAGE) {
        let name = format!("{} · {}", target.title, target.call.member);
        if catalog::operator_only(&target.call.member) {
            label(world, parent, &format!("{name} · manual"), 16.);
        } else {
            control(world, parent, &name, Editor::Choose(target.call));
        }
    }
    let row = row(world, parent);
    if panel.targets > 0 {
        control(world, row, "Previous", Editor::Targets(panel.targets - 1));
    }
    if start.saturating_add(PER_PAGE) < count {
        control(world, row, "Next", Editor::Targets(panel.targets + 1));
    }
    control(world, row, "Refresh", Editor::Targets(0));
}

fn drafts(world: &mut World, parent: Entity) {
    source(world, parent, "draft", "Draft JSON", "");
    source(world, parent, "event", "Input event", "{}");
    group(
        world,
        parent,
        [
            ("Validate", Editor::Validate),
            ("Preview", Editor::Preview),
            ("Install", Editor::Install),
        ],
    );
    selected(world, parent);
    group(
        world,
        parent,
        [
            ("Load draft", Editor::Inspect),
            ("Replace revision", Editor::Replace),
        ],
    );
    source(world, parent, "runtime", "Runtime JSON", r#""rule""#);
    label(
        world,
        parent,
        "A verified model fills this field. Check its inputs and outputs, then use /model in the draft's action conditions or slots.",
        15.,
    );
    control(world, parent, "Set draft runtime", Editor::Runtime);
    field(world, parent, "fiote", "Fiote or conversation UID", "");
    group(
        world,
        parent,
        [
            ("Allow in draft", Editor::Fiote(true)),
            ("Remove from draft", Editor::Fiote(false)),
        ],
    );
    label(
        world,
        parent,
        "A conversation can inspect and run this behavior after you install and enable it. Use the Fiote UID to include all its conversations. Replace the revision to revoke access.",
        15.,
    );
}

fn library(world: &mut World, parent: Entity, panel: &Panel) {
    control(world, parent, "Refresh bindings", Editor::List);
    for (title, id, pending) in &panel.bindings {
        control(
            world,
            parent,
            title,
            Editor::Select(id.clone(), pending.clone()),
        );
    }
    selected(world, parent);
    group(
        world,
        parent,
        [
            ("Load draft", Editor::Inspect),
            ("Enable", Editor::Change(Change::Enable)),
            ("Pause", Editor::Change(Change::Pause)),
            ("Resume", Editor::Change(Change::Resume)),
            ("Release", Editor::Change(Change::Release)),
            ("Disable", Editor::Change(Change::Disable)),
            ("Remove", Editor::Change(Change::Remove)),
        ],
    );
    source(world, parent, "event", "Input event", "{}");
    group(
        world,
        parent,
        [("Propose", Editor::Propose), ("Run", Editor::Invoke)],
    );
    field(world, parent, "ticket", "Decision ticket", "");
    group(
        world,
        parent,
        [
            ("Accept", Editor::Review(true)),
            ("Decline", Editor::Review(false)),
            ("Replay", Editor::Replay),
        ],
    );
    field(world, parent, "after", "After sequence", "0");
    control(world, parent, "History", Editor::History);
    source(
        world,
        parent,
        "evidence",
        "Evidence for an interrupted decision",
        "",
    );
    group(
        world,
        parent,
        [
            ("Confirm applied", Editor::Reconcile(true)),
            ("Confirm absent", Editor::Reconcile(false)),
        ],
    );
}

fn laboratory(world: &mut World, parent: Entity) {
    source(
        world,
        parent,
        "library",
        "Library filter and feature mapping",
        "{}",
    );
    control(
        world,
        parent,
        "Browse models and providers",
        Editor::Policies,
    );
    control(world, parent, "List training jobs", Editor::Jobs);
    field(
        world,
        parent,
        "provider",
        "Training provider, blank for built-in methods",
        "",
    );
    source(
        world,
        parent,
        "operation",
        "Training operation JSON",
        r#""List""#,
    );
    control(world, parent, "Send training operation", Editor::Train);
    field(world, parent, "job", "Job ID", "");
    let buttons = row(world, parent);
    for name in [
        "Estimate", "Enqueue", "Start", "Step", "Pause", "Resume", "Inspect", "Evaluate", "Export",
        "Cancel",
    ] {
        control(world, buttons, name, Editor::Job(name.into()));
    }
    control(
        world,
        parent,
        "Verify job model and save artifact",
        Editor::Publish,
    );
    source(world, parent, "task", "Model task JSON", "{}");
    control(world, parent, "Send model task", Editor::Model);
    field(world, parent, "branch", "Experiment branch", "main");
    source(
        world,
        parent,
        "site",
        "Site operation JSON",
        super::author::DEFAULT_BRANCH,
    );
    control(world, parent, "Send site operation", Editor::Site);
    if world.resource::<crate::app::Mobile>().identity == crate::session::Identity::Owner {
        field(world, parent, "connection", "Connection name", "laboratory");
        field(world, parent, "socket", "Private socket path", "");
        group(
            world,
            parent,
            [
                ("Attach provider", Editor::Attach(true)),
                ("Disconnect", Editor::Attach(false)),
            ],
        );
    }
}

fn karma(world: &mut World, parent: Entity) {
    selected(world, parent);
    field(world, parent, "program", "Rule, Signal or Program UID", "");
    label(
        world,
        parent,
        "Add the source UID to your draft, then install or replace it and enable the new revision.",
        15.,
    );
    control(world, parent, "Allow source in draft", Editor::Grant);
    field(world, parent, "target", "Destination Record UID", "");
    source(
        world,
        parent,
        "activation",
        "Activation options JSON",
        super::author::DEFAULT_BINDING,
    );
    if world.resource::<crate::app::Mobile>().karma.is_some() {
        control(world, parent, "Set draft consequence", Editor::Consequence);
    }
    field(world, parent, "template", "Program Act template", "");
    group(
        world,
        parent,
        [
            ("Connect", Editor::Connect(true)),
            ("Disconnect", Editor::Connect(false)),
            ("Trigger Program", Editor::Trigger),
        ],
    );
    label(
        world,
        parent,
        "Triggering closes this panel so the Program can use the screen. Open Reply to see its occurrence.",
        15.,
    );
}

fn requests(world: &mut World, parent: Entity) {
    group(
        world,
        parent,
        [("Owners", Editor::Owners), ("Coverage", Editor::Coverage)],
    );
    field(world, parent, "owner", "Owner", "mobile");
    field(
        world,
        parent,
        "member",
        "Operation, blank for full schema",
        "",
    );
    control(world, parent, "Describe", Editor::Describe);
    source(world, parent, "query", "Discovery query", "{}");
    control(world, parent, "Discover", Editor::Discover);
    source(
        world,
        parent,
        "call",
        "Selected call JSON",
        super::DEFAULT_CALL,
    );
    group(
        world,
        parent,
        [
            ("Read", Editor::Read),
            ("Reading offer", Editor::Offer(false)),
            ("Action offer", Editor::Offer(true)),
        ],
    );
    field(world, parent, "reading", "Reading name", "input");
    group(
        world,
        parent,
        [
            ("Add reading", Editor::AddReading),
            ("Add reviewed action", Editor::AddAction),
        ],
    );
    source(
        world,
        parent,
        "request",
        "Geist request JSON",
        DEFAULT_REQUEST,
    );
    control(world, parent, "Send request", Editor::Submit);
}

fn response(world: &mut World, parent: Entity, panel: &Panel) {
    if panel.confirm.is_some() {
        label(
            world,
            parent,
            "Review the exact request before sending it to this Cell.",
            17.,
        );
    }
    if panel.confirm.is_none() {
        let start = panel.options;
        let choices = &panel.catalogue.choices;
        for (i, (name, _)) in choices.iter().enumerate().skip(start).take(PER_PAGE) {
            control(world, parent, name, Editor::Pick(i));
        }
        if !choices.is_empty() || panel.catalogue.next.is_some() {
            let nav = row(world, parent);
            if start > 0 {
                control(
                    world,
                    nav,
                    "Earlier choices",
                    Editor::Options(start.saturating_sub(PER_PAGE)),
                );
            }
            if start + PER_PAGE < choices.len() {
                control(
                    world,
                    nav,
                    "Later choices",
                    Editor::Options(start + PER_PAGE),
                );
            }
            if panel.catalogue.next.is_some() {
                control(world, nav, "More results", Editor::More);
            }
        }
    }
    let mut chars = panel
        .response
        .chars()
        .skip(panel.page.saturating_mul(CHARS));
    let part = chars.by_ref().take(CHARS).collect::<String>();
    label(world, parent, &part, 15.);
    let row = row(world, parent);
    if panel.page > 0 {
        control(world, row, "Previous", Editor::Response(panel.page - 1));
    }
    if chars.next().is_some() {
        control(world, row, "Next", Editor::Response(panel.page + 1));
    }
    if panel.confirm.is_some() {
        group(
            world,
            parent,
            [
                ("Send this request", Editor::Confirm),
                ("Cancel", Editor::Cancel),
            ],
        );
    }
}

pub(super) fn draw(world: &mut World, panel: &Panel) {
    let modal = crate::safe_area::modal(world);
    let parent = world
        .spawn((WindowRoot, modal, GlobalZIndex(200), BackgroundColor(PAPER)))
        .id();
    let header = row(world, parent);
    label(world, header, "Geist", 24.);
    control(world, header, "Close", Editor::Close);
    if !panel.message.is_empty() {
        label(world, parent, &panel.message, 16.);
    }
    if panel.pending.is_some() {
        return;
    }
    if panel.confirm.is_none() {
        group(
            world,
            parent,
            [
                ("Screen", Editor::Targets(0)),
                ("Draft", Editor::Draft),
                ("Bindings", Editor::Library),
                ("Laboratory", Editor::Laboratory),
                ("Karma", Editor::Karma),
                ("Requests", Editor::Requests),
                ("Reply", Editor::Response(0)),
            ],
        );
    }
    match panel.tab {
        Tab::Targets => targets(world, parent, panel),
        Tab::Draft => drafts(world, parent),
        Tab::Library => library(world, parent, panel),
        Tab::Laboratory => laboratory(world, parent),
        Tab::Karma => karma(world, parent),
        Tab::Requests => requests(world, parent),
        Tab::Response => response(world, parent, panel),
    }
}
