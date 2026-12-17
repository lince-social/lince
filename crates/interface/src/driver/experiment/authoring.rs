//! The authoring-path inventory of Ailuros 01: "Inventory the paths from the Store, Laboratory
//! and Karma into the model, solver, firmware and export owners. For each, distinguish a fixed
//! example, editable parameters and a complete create, edit, save and reopen workflow. Retain
//! B42, B43 and the bracket as regression examples."
//!
//! Each row below was read off the repository, not off an intention, and the level is the
//! weakest of the four steps the path actually supports:
//!
//! | Level | What must be true |
//! | --- | --- |
//! | [`Level::FixedExample`] | The path runs a pinned fixture. No value a builder types reaches it. |
//! | [`Level::EditableParameters`] | A builder types values and the path recomputes, but no source is created, saved and reopened through it. |
//! | [`Level::FullWorkflow`] | A builder creates the thing, edits it, saves it and reopens it, all through installed controls. |
//!
//! A prepared Laboratory fixture is a **fixed example**. Reporting one as a workflow is exactly
//! the overclaim this inventory exists to prevent, so a bench with no text input is
//! `FixedExample` however convincing its output looks.
//!
//! The honest answer for Karma is that it reaches none of the four owners: its Castle authors
//! transfer-policy and scheduling drafts, and no path leads from it to a model, a solver, a
//! firmware image or an export. That absence is recorded as a row rather than left out, because
//! stage 01 asks for the inventory, not for the successes.

/// How complete one authoring path is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// A pinned fixture. Nothing a builder types reaches it.
    FixedExample,
    /// Typed values reach it and it recomputes, but nothing is created, saved and reopened.
    EditableParameters,
    /// Create, edit, save and reopen, all through installed controls.
    FullWorkflow,
}

impl Level {
    /// The level in the words stage 01 uses.
    pub fn words(self) -> &'static str {
        match self {
            Level::FixedExample => "fixed example",
            Level::EditableParameters => "editable parameters",
            Level::FullWorkflow => "create, edit, save and reopen",
        }
    }
}

/// One path from an entry point into an owner, and how complete it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuthoringPath {
    /// Where a builder starts: a store entry, a Laboratory bench or a Karma Castle.
    pub entry: &'static str,
    /// Which owner it reaches.
    pub owner: &'static str,
    /// How complete the path is.
    pub level: Level,
}

/// Every path from the Store, the Laboratory and Karma into the model, solver, firmware and
/// export owners, as the repository has them.
///
/// `B42`, `B43` and the bracket stay here as the named regression examples stage 01 asks to
/// retain: `B42` is `lince_kernel::ports::b42`, the coupled-port bench; `B43` is
/// `crates/ecad/tests/fixtures/b43.json`, which the Named nets driver reopens byte for byte; the
/// bracket is `lince_laboratory::bracket`, which the Dimensioned solid Castle edits.
pub fn authoring_paths() -> &'static [AuthoringPath] {
    const PATHS: &[AuthoringPath] = &[
        // Store → project session. New project, Add, Save revision, Open: all four steps exist.
        AuthoringPath {
            entry: "Store · Ailuros Project (workspace.ailuros_project)",
            owner: "project session · lince-ailuros-project",
            level: Level::FullWorkflow,
        },
        // Store → model owner. The bracket regression example: typed sketch parameters, an
        // accepted solid persisted in the item's settings and decoded again on reopen.
        AuthoringPath {
            entry: "Store · Dimensioned solid (workspace.bracket_editor) · the bracket regression",
            owner: "model · lince-laboratory::bracket in a confined worker",
            level: Level::FullWorkflow,
        },
        // Store → firmware owner. The device definition is editable and persisted, but no
        // firmware source is created here: the Castle runs an ELF the builder supplies.
        AuthoringPath {
            entry: "Store · Simulated firmware devices (laboratory.firmware_mcu)",
            owner: "firmware · confined MCU worker",
            level: Level::EditableParameters,
        },
        // Store → export owner. Two typed fields, no saved and reopened drawing.
        AuthoringPath {
            entry: "Store · Manufacturing drawing (workspace.shop_drawing)",
            owner: "export · drawing and inspection output",
            level: Level::EditableParameters,
        },
        // Store → solver owner, three pinned fixtures with no text input at all.
        AuthoringPath {
            entry: "Store · Electrothermal feedback (laboratory.thermistor)",
            owner: "solver · lince-network-solver",
            level: Level::FixedExample,
        },
        AuthoringPath {
            entry: "Store · Routed trace resistance (laboratory.trace_resistance)",
            owner: "export · lince-ecad::routing geometry",
            level: Level::FixedExample,
        },
        AuthoringPath {
            entry: "Store · LED characteristic (laboratory.led_curve)",
            owner: "model · lince-ecad fixture LED_RED",
            level: Level::FixedExample,
        },
        AuthoringPath {
            entry: "Store · Laminate layup (workspace.laminate)",
            owner: "model · laminate stack",
            level: Level::FixedExample,
        },
        // Laboratory → solver and model owners. Every one of these is a button that runs a
        // pinned fixture and prints lines; none takes a typed value.
        AuthoringPath {
            entry: "Laboratory · Named nets · the B43 regression",
            owner: "model · lince-ecad Document, prototype and wiring",
            level: Level::FixedExample,
        },
        AuthoringPath {
            entry: "Laboratory · Circuit experiment",
            owner: "solver · lince-network-instruments::experiment",
            level: Level::FixedExample,
        },
        AuthoringPath {
            entry: "Laboratory · Small circuit",
            owner: "solver · lince-network-solver",
            level: Level::FixedExample,
        },
        // Laboratory → solver owner through fixture B42's bench. A builder picks a device and a
        // port and the kernel checks the proposal before it is accepted, so it is more than a
        // fixed example; nothing is created, saved and reopened, so it is not a workflow.
        AuthoringPath {
            entry: "Laboratory · Typed ports · the B42 regression",
            owner: "solver · lince-kernel::ports::b42 bench",
            level: Level::EditableParameters,
        },
        // Karma. Recorded because the inventory asks for the paths, and this is what is there.
        AuthoringPath {
            entry: "Karma · Karma Castle",
            owner: "none · transfer-policy and schedule drafts reach no model, solver, firmware \
                    or export owner",
            level: Level::EditableParameters,
        },
    ];
    PATHS
}

/// The inventory as one line per path.
pub fn inventory_lines() -> Vec<String> {
    authoring_paths()
        .iter()
        .map(|p| format!("{} → {} · {}", p.entry, p.owner, p.level.words()))
        .collect()
}

/// The named regression examples stage 01 asks to retain, and where each lives.
#[allow(dead_code, reason = "only tests use it; no caller yet")]
pub fn regressions() -> [(&'static str, &'static str); 3] {
    [
        ("B42", "lince_kernel::ports::b42"),
        ("B43", "crates/ecad/tests/fixtures/b43.json"),
        ("the bracket", "lince_laboratory::bracket"),
    ]
}
