//! The **authoring-path inventory** of Ailuros 01: every path from the Store, the Laboratory and
//! Karma into the model, solver, firmware and export owners, each at the level its evidence
//! proves.
//!
//! **Levels are measured, never asserted.** Which paths exist is read off the repository (the
//! Store entries, the Laboratory benches and Karma's firmware form, named by their own constants
//! where they have one). How far each path goes is read off the bundled interface cases
//! ([`crate::driver::suite::BUNDLED`]), which drive the installed controls:
//!
//! | Level | What a bundled case must do |
//! | --- | --- |
//! | [`Level::FixedExample`] | Reach the entry: place the Store item, or open the Laboratory bench. |
//! | [`Level::EditableParameters`] | Then type into a field of it, or choose in one of its lists. |
//! | [`Level::FullWorkflow`] | Then relaunch Lince over the same data and reach the entry again: what was created and edited was saved and reopened. |
//!
//! A path no bundled case reaches is reported as **not exercised**, not promoted to a fixed
//! example: claiming even that would be an assertion with no evidence behind it. A level only
//! rises when a case proves it, and falls when the case that proved it is removed.
//!
//! **Regression examples.** B42 (`lince_kernel::ports::b42`, behind Typed ports), B43
//! (`crates/ecad/tests/fixtures/b43.json`, which Named nets reopens) and the bracket
//! (`lince_laboratory::bracket`, behind Dimensioned solid) are kept as named rows.
//!
//! **Blank and existing projects.** Each row also says whether its entry offers a blank Ailuros
//! project and opening an existing one. The Store's Ailuros Project offers both directly,
//! and Laboratory and Karma place it through New Ailuros project and Open .ailuros.

use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use lince_content::rows::{NodeIdx, Role};
use lince_content::world::World;
use lince_controls::look;

use super::Castle;
use crate::driver::case::{Case, GrantMode, Line, Step, Target};

/// Where a builder starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// An item placed from the Store.
    Store,
    /// A bench opened in the Laboratory item.
    Laboratory,
    /// A form of the Karma Castle.
    Karma,
}

impl Origin {
    fn words(self) -> &'static str {
        match self {
            Origin::Store => "Store",
            Origin::Laboratory => "Laboratory",
            Origin::Karma => "Karma",
        }
    }
}

/// The owner a path reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    Model,
    Solver,
    Firmware,
    Export,
}

impl Owner {
    fn words(self) -> &'static str {
        match self {
            Owner::Model => "model",
            Owner::Solver => "solver",
            Owner::Firmware => "firmware",
            Owner::Export => "export",
        }
    }
}

/// How far a path goes, as a bundled case proves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Level {
    /// A case reaches the entry and runs what it holds; nothing typed reaches it.
    FixedExample,
    /// A case types or chooses values in it.
    EditableParameters,
    /// A case creates and edits it, and Lince relaunched over the same data reaches it again.
    FullWorkflow,
}

impl Level {
    /// The level in the words stage 01 uses.
    pub(crate) fn words(self) -> &'static str {
        match self {
            Level::FixedExample => "fixed example",
            Level::EditableParameters => "editable parameters",
            Level::FullWorkflow => "create, edit, save and reopen",
        }
    }
}

/// One path: where it starts, the control title a case reaches it by, and the owner it feeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Path {
    pub origin: Origin,
    /// The Store item's title, the Laboratory bench's button or Karma's Castle title.
    pub entry: &'static str,
    /// The code the path reaches.
    pub reaches: &'static str,
    pub owner: Owner,
    /// The named regression example this path keeps, and where it lives.
    pub regression: Option<(&'static str, &'static str)>,
}

/// The title of the Laboratory item a bench is opened in.
const LABORATORY: &str = "Laboratory";
/// The Karma Castle's Store title (`crate::life::KARMA`'s entry).
const KARMA: &str = "Karma Castle";
/// The Laboratory bench of B42 (`panel::ports::TITLE`, private to the panel).
const TYPED_PORTS: &str = "Typed ports";

/// Every path from the Store, the Laboratory and Karma into the four owners.
pub(crate) const PATHS: &[Path] = &[
    Path {
        origin: Origin::Store,
        entry: super::ENTRY.name,
        reaches: "lince-ailuros-project: sources packed as .ailuros and workshop handoffs",
        owner: Owner::Export,
        regression: None,
    },
    Path {
        origin: Origin::Store,
        entry: crate::driver::bracket_editor::ENTRY.name,
        reaches: "lince_laboratory::bracket in a confined worker",
        owner: Owner::Model,
        regression: Some(("the bracket", "lince_laboratory::bracket")),
    },
    Path {
        origin: Origin::Store,
        entry: crate::driver::laminate::ENTRY.name,
        reaches: "the laminate stack model",
        owner: Owner::Model,
        regression: None,
    },
    Path {
        origin: Origin::Store,
        entry: crate::driver::led_curve::ENTRY.name,
        reaches: "lince-ecad's fixture LED model",
        owner: Owner::Model,
        regression: None,
    },
    Path {
        origin: Origin::Store,
        entry: crate::driver::thermistor::ENTRY.name,
        reaches: "lince-network-solver, electrothermal",
        owner: Owner::Solver,
        regression: None,
    },
    Path {
        origin: Origin::Store,
        entry: crate::driver::steady_heat::ENTRY.name,
        reaches: "the steady heat-flow solver",
        owner: Owner::Solver,
        regression: None,
    },
    Path {
        origin: Origin::Store,
        entry: crate::driver::firmware_mcu::ENTRY.name,
        reaches: "the confined MCU worker running a supplied image",
        owner: Owner::Firmware,
        regression: None,
    },
    Path {
        origin: Origin::Store,
        entry: crate::driver::shop_drawing::ENTRY.name,
        reaches: "drawing and inspection output",
        owner: Owner::Export,
        regression: None,
    },
    Path {
        origin: Origin::Store,
        entry: crate::driver::trace_resistance::ENTRY.name,
        reaches: "lince-ecad routing geometry",
        owner: Owner::Export,
        regression: None,
    },
    Path {
        origin: Origin::Laboratory,
        entry: super::NEW_PROJECT_OFFER,
        reaches: "Ailuros Project from a blank sheet or Open .ailuros",
        owner: Owner::Export,
        regression: None,
    },
    Path {
        origin: Origin::Laboratory,
        entry: crate::driver::named_nets::BENCH,
        reaches: "lince-ecad Document, prototype and wiring",
        owner: Owner::Model,
        regression: Some(("B43", "crates/ecad/tests/fixtures/b43.json")),
    },
    Path {
        origin: Origin::Laboratory,
        entry: crate::driver::small_circuit::BENCH,
        reaches: "lince-network-solver",
        owner: Owner::Solver,
        regression: None,
    },
    Path {
        origin: Origin::Laboratory,
        entry: crate::driver::experiment::BENCH,
        reaches: "lince-network-instruments::experiment",
        owner: Owner::Solver,
        regression: None,
    },
    Path {
        origin: Origin::Laboratory,
        entry: TYPED_PORTS,
        reaches: "lince_kernel::ports::b42's coupled-port bench",
        owner: Owner::Solver,
        regression: Some(("B42", "lince_kernel::ports::b42")),
    },
    Path {
        origin: Origin::Karma,
        entry: KARMA,
        reaches: "lince_life::karma::firmware: create, compile and install ESP firmware \
                  (K117–K131)",
        owner: Owner::Firmware,
        regression: None,
    },
];

/// Entries that offer both a blank Ailuros project and opening an existing one.
pub(crate) const OFFERS: &[&str] = &[super::ENTRY.name, super::NEW_PROJECT_OFFER, KARMA];

/// One path at the level its evidence proves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub path: Path,
    /// `None`: no bundled case reaches it.
    pub level: Option<Level>,
    /// The case that proves the level, by file name.
    pub proof: Option<String>,
}

impl Row {
    /// The row as the panel reads it.
    pub(crate) fn line(&self) -> String {
        let p = &self.path;
        let level = match (&self.level, &self.proof) {
            (Some(level), Some(proof)) => format!("{} ({proof})", level.words()),
            _ => "not exercised: no bundled case reaches it".to_owned(),
        };
        let regression = p
            .regression
            .map(|(name, at)| format!(" · regression {name}: {at}"))
            .unwrap_or_default();
        let offers = if OFFERS.contains(&p.entry) {
            " · offers a blank project and Open"
        } else {
            ""
        };
        format!(
            "{} · {} → {}: {} · {level}{regression}{offers}",
            p.origin.words(),
            p.entry,
            p.owner.words(),
            p.reaches
        )
    }
}

/// Whether `target` is a control named `name` (a `*` in the case's name matches any run).
fn names(target: &Target, name: &str) -> bool {
    let mut rest = name;
    let parts: Vec<&str> = target.name.split('*').collect();
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            let Some(after) = rest.strip_prefix(part) else {
                return false;
            };
            rest = after;
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            let Some(at) = rest.find(part) else {
                return false;
            };
            rest = &rest[at + part.len()..];
        }
    }
    rest.is_empty()
}

/// What one step does to a path: reach it, act inside it, or neither.
enum Touch {
    Reach,
    Inside,
    Elsewhere,
}

/// Follows one case's steps for `path`; `open` carries whether the path's bench is the one
/// shown across the step, and `relaunched` whether a relaunch came after an edit.
#[derive(Clone, Copy)]
struct Trail {
    reached: bool,
    edited: bool,
    relaunched: bool,
    reopened: bool,
    open: bool,
}

impl Trail {
    fn new() -> Trail {
        Trail {
            reached: false,
            edited: false,
            relaunched: false,
            reopened: false,
            open: false,
        }
    }

    fn level(&self) -> Option<Level> {
        match (self.reached, self.edited, self.reopened) {
            (true, true, true) => Some(Level::FullWorkflow),
            (true, true, false) => Some(Level::EditableParameters),
            (true, false, _) => Some(Level::FixedExample),
            (false, ..) => None,
        }
    }

    fn touch(&mut self, path: &Path, target: &Target) -> Touch {
        match path.origin {
            Origin::Store | Origin::Karma => {
                if target.within.as_deref() == Some(path.entry) {
                    Touch::Inside
                } else {
                    Touch::Elsewhere
                }
            }
            Origin::Laboratory => {
                if target.within.as_deref() != Some(LABORATORY) {
                    return Touch::Elsewhere;
                }
                if names(target, path.entry) {
                    self.open = true;
                    return Touch::Reach;
                }
                // Another bench opened in the Laboratory closes this one.
                if PATHS
                    .iter()
                    .any(|p| p.origin == Origin::Laboratory && names(target, p.entry))
                {
                    self.open = false;
                }
                if self.open {
                    Touch::Inside
                } else {
                    Touch::Elsewhere
                }
            }
        }
    }

    fn step(&mut self, path: &Path, line: &Line, next: Option<&Line>) {
        let reach = |trail: &mut Trail| {
            trail.reached = true;
            if trail.relaunched {
                trail.reopened = true;
            }
        };
        match &line.step {
            Step::Place(name) if path.origin != Origin::Laboratory && name == path.entry => {
                // A placement after a relaunch is a new item, not the one saved.
                self.reached = true;
            }
            Step::Relaunch => {
                self.open = false;
                if self.edited {
                    self.relaunched = true;
                }
            }
            Step::Click(target, _) => match self.touch(path, target) {
                Touch::Reach => reach(self),
                Touch::Inside => {
                    reach(self);
                    let field = target.role == Some(Role::TextInput);
                    let typed = next.is_some_and(|n| matches!(n.step, Step::Type(_)));
                    if field && typed && !self.relaunched {
                        self.edited = true;
                    }
                }
                Touch::Elsewhere => {}
            },
            Step::Choose(target, _) => {
                if let Touch::Inside = self.touch(path, target) {
                    reach(self);
                    if !self.relaunched {
                        self.edited = true;
                    }
                }
            }
            Step::Expect(target, _) | Step::Gone(target) => {
                if let Touch::Inside = self.touch(path, target) {
                    reach(self);
                }
            }
            _ => {}
        }
    }
}

/// Recovery follows a shared journal. A fresh installation instead follows
/// only the grant and producer that supply its verified input. Two recipients
/// choosing the same folder name never share a journal.
pub(crate) fn measure(path: &Path, cases: &[Case]) -> (Option<Level>, Option<String>) {
    use std::collections::BTreeMap;
    let mut best: (Option<Level>, Option<String>) = (None, None);
    let mut journals = BTreeMap::<&str, Trail>::new();
    let mut delivered = BTreeMap::<(&str, &str), Trail>::new();
    for case in cases {
        let mut trail = Trail::new();
        if case.recipient {
            for input in case.input_grants() {
                let mut matches = case.after.iter().filter_map(|producer| {
                    delivered.get(&(producer.as_str(), input.path.as_str()))
                });
                if let Some(origin) = matches.next()
                    && matches.next().is_none()
                    && origin.edited
                {
                    trail.reached = true;
                    trail.edited = true;
                }
            }
        } else if let Some(data) = case.data.as_deref()
            && let Some(previous) = journals.get(data)
        {
            trail = *previous;
            trail.open = false;
        }
        for (i, line) in case.steps.iter().enumerate() {
            trail.step(path, line, case.steps.get(i + 1));
        }
        if case.recipient {
            for grant in case.grants.iter().filter(|g| g.mode != GrantMode::Read) {
                delivered.insert((case.name.as_str(), grant.path.as_str()), trail);
            }
        } else if let Some(data) = case.data.as_deref() {
            journals.insert(data, trail);
        }
        let level = trail.level();
        if level > best.0 {
            best = (level, Some(case.name.clone()));
        }
    }
    best
}

/// The bundled cases, parsed once. A case that does not parse proves nothing.
fn bundled() -> &'static [Case] {
    static CASES: OnceLock<Vec<Case>> = OnceLock::new();
    CASES.get_or_init(|| {
        crate::driver::suite::BUNDLED
            .iter()
            .filter_map(|(path, source)| crate::driver::case::parse(path, source).ok())
            .collect()
    })
}

/// Every path at the level the bundled cases prove.
pub(crate) fn inventory() -> Vec<Row> {
    PATHS
        .iter()
        .map(|path| {
            let (level, proof) = measure(path, bundled());
            Row {
                path: *path,
                level,
                proof,
            }
        })
        .collect()
}

/// The counts the panel's summary reads: paths, then each level, then those not exercised.
pub(crate) fn summary(rows: &[Row]) -> String {
    let count = |level: Option<Level>| rows.iter().filter(|r| r.level == level).count();
    format!(
        "{} paths · {} create, edit, save and reopen · {} editable parameters · {} fixed \
         examples · {} not exercised",
        rows.len(),
        count(Some(Level::FullWorkflow)),
        count(Some(Level::EditableParameters)),
        count(Some(Level::FixedExample)),
        count(None)
    )
}

/// The `Authoring paths` summary and one `Authoring path · <entry>` line per path, under
/// `parent`. The inventory is a property of this build, not of the open project.
pub(crate) fn status(w: &mut World, parent: NodeIdx, _view: &Rc<Castle>) {
    let rows = Rc::new(inventory());
    let all = rows.clone();
    look::status(w, parent, "Authoring paths", move |_| {
        Arc::from(summary(&all))
    });
    for (i, row) in rows.iter().enumerate() {
        let rows = rows.clone();
        look::status(
            w,
            parent,
            &format!("Authoring path · {}", row.path.entry),
            move |_| Arc::from(rows[i].line()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(name: &str, source: &str) -> Case {
        crate::driver::case::parse(name, source).expect("the case parses")
    }

    const STORE: Path = Path {
        origin: Origin::Store,
        entry: "Dimensioned solid",
        reaches: "test",
        owner: Owner::Model,
        regression: None,
    };

    const BENCH: Path = Path {
        origin: Origin::Laboratory,
        entry: "Named nets",
        reaches: "test",
        owner: Owner::Model,
        regression: None,
    };

    #[test]
    fn a_level_rises_only_with_the_step_that_proves_it() {
        let placed = case("a.case", "case a\nplace \"Dimensioned solid\"\n");
        assert_eq!(measure(&STORE, &[placed]).0, Some(Level::FixedExample));
        let typed = case(
            "b.case",
            "case b\nplace \"Dimensioned solid\"\nclick field \"Width\" in \"Dimensioned solid\"\n\
             type \"12\"\n",
        );
        assert_eq!(measure(&STORE, &[typed.clone()]).0, Some(Level::EditableParameters));
        // A relaunch over other data reopens nothing of this run.
        let elsewhere = case(
            "c.case",
            "case c\ndata \"other\"\nrelaunch\nwait for label \"Width\" in \"Dimensioned solid\"\n",
        );
        assert_eq!(
            measure(&STORE, &[typed, elsewhere]).0,
            Some(Level::EditableParameters)
        );
        // The same edit saved under shared data and reached after a relaunch is a workflow.
        let saved = case(
            "d.case",
            "case d\ndata \"solid\"\nplace \"Dimensioned solid\"\n\
             click field \"Width\" in \"Dimensioned solid\"\ntype \"12\"\n",
        );
        let reopened = case(
            "e.case",
            "case e\ndata \"solid\"\nrelaunch\n\
             wait for field \"Width\" in \"Dimensioned solid\" value \"12\"\n",
        );
        assert_eq!(
            measure(&STORE, &[saved.clone(), reopened.clone()]),
            (Some(Level::FullWorkflow), Some("e".to_owned()))
        );
        // Reopened before anything was edited proves no save.
        assert_eq!(
            measure(&STORE, &[reopened, saved]).0,
            Some(Level::EditableParameters)
        );
        // Another item's field is not this one's.
        let other = case(
            "f.case",
            "case f\nplace \"Dimensioned solid\"\nclick field \"Width\" in \"Laminate layup\"\n\
             type \"3\"\n",
        );
        assert_eq!(measure(&STORE, &[other]).0, Some(Level::FixedExample));
        assert_eq!(measure(&STORE, &[]).0, None);
    }

    #[test]
    fn a_recipient_follows_the_producer_and_grant_not_the_data_folder_name() {
        let saved = case("save.case", concat!(
            "case save\nrecipient\ndata \"solid\"\ngrant create \"work/saved.ailuros\"\n",
            "place \"Dimensioned solid\"\nclick field \"Width\" in \"Dimensioned solid\"\ntype \"12\"\n",
        ));
        let reopen = |producer: &str, file: &str, data: &str| case("open.case", &format!(
            "case open\nrecipient\ndata \"{data}\"\nafter \"{producer}\"\ngrant read \"{file}\"\n\
             relaunch\nwait for field \"Width\" in \"Dimensioned solid\" value \"12\"\n"
        ));
        let level = |next| measure(&STORE, &[saved.clone(), next]).0;
        assert_eq!(level(reopen("save", "work/saved.ailuros", "new")), Some(Level::FullWorkflow));
        assert_eq!(level(reopen("other", "work/saved.ailuros", "solid")), Some(Level::EditableParameters));
        assert_eq!(level(reopen("save", "other.ailuros", "solid")), Some(Level::EditableParameters));
    }

    #[test]
    fn a_laboratory_bench_is_reached_by_its_button_and_left_by_another() {
        let opened = case(
            "g.case",
            "case g\nplace \"Laboratory\"\nclick button \"Named nets\" in \"Laboratory\"\n\
             click button \"Small circuit\" in \"Laboratory\"\n\
             click field \"Supply\" in \"Laboratory\"\ntype \"5\"\n",
        );
        // The field belongs to Small circuit, opened after Named nets.
        assert_eq!(measure(&BENCH, &[opened]).0, Some(Level::FixedExample));
        let typed = case(
            "h.case",
            "case h\nplace \"Laboratory\"\nclick button \"Named nets\" in \"Laboratory\"\n\
             click field \"Net\" in \"Laboratory\"\ntype \"VCC\"\n",
        );
        assert_eq!(measure(&BENCH, &[typed]).0, Some(Level::EditableParameters));
    }

    #[test]
    fn the_inventory_keeps_every_origin_owner_and_regression() {
        let rows = inventory();
        assert_eq!(rows.len(), PATHS.len());
        for origin in [Origin::Store, Origin::Laboratory, Origin::Karma] {
            assert!(rows.iter().any(|r| r.path.origin == origin), "{origin:?}");
        }
        for owner in [Owner::Model, Owner::Solver, Owner::Firmware, Owner::Export] {
            assert!(rows.iter().any(|r| r.path.owner == owner), "{owner:?}");
        }
        let regressions: Vec<&str> = rows
            .iter()
            .filter_map(|r| r.path.regression.map(|(name, _)| name))
            .collect();
        assert_eq!(regressions, ["the bracket", "B43", "B42"]);
        // The B43 fixture is where the row says.
        let b43 = concat!(env!("CARGO_MANIFEST_DIR"), "/../ecad/tests/fixtures/b43.json");
        assert!(std::path::Path::new(b43).is_file(), "{b43}");
        // Ailuros Project is created, edited, saved and reopened by the blank-project cases; it
        // and the Laboratory and Karma entries offer a blank project and Open.
        let project = rows
            .iter()
            .find(|r| r.path.entry == "Ailuros Project")
            .expect("the project row");
        assert_eq!(project.level, Some(Level::FullWorkflow), "{}", project.line());
        assert!(project.line().ends_with("offers a blank project and Open"));
        let karma = rows
            .iter()
            .find(|r| r.path.entry == KARMA)
            .expect("the Karma row");
        assert!(karma.line().ends_with("offers a blank project and Open"));
        let lab = rows
            .iter()
            .find(|r| r.path.entry == super::super::NEW_PROJECT_OFFER)
            .expect("the Laboratory project entry");
        assert_eq!(lab.proof.as_deref(), Some("ailuros_laboratory_offers"));
        assert!(lab.line().ends_with("offers a blank project and Open"));
        assert_eq!(
            rows.iter().filter(|r| r.line().contains("offers a blank")).count(),
            3
        );
        // Every bundled case parses, so none is silently dropped from the evidence.
        assert_eq!(bundled().len(), crate::driver::suite::BUNDLED.len());
        assert!(summary(&rows).starts_with(&format!("{} paths · ", rows.len())));
    }
}
