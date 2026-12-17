//! General selection and comparison over `lince_ecad`, moved out of the Named nets bench
//! (Ailuros 10, "Move general selection and comparison out of
//! `crates/interface/src/driver/named_nets.rs`").
//!
//! Nothing here takes a `World` or an `ItemId`, so the Castle, the bench and the driver cases all
//! call the same functions. Three partitions of one design's terminals are available, and they
//! are never merged:
//!
//! | Partition | Built from | Function |
//! | --- | --- | --- |
//! | intended | the sheet's nets — pin anchors, junctions, labels and hierarchy | [`sheet_partition`], [`sheet_graph`] |
//! | realized | occupied holes and conductive paths alone | [`strip_partition`] |
//! | routed | copper islands alone | [`routed_partition`] |
//!
//! The realized and routed graphs are built by [`lince_ecad::wiring::partitions`] and the
//! intended one by [`lince_ecad::kicad::sheet`] or the design's own nets; this module binds and
//! presents them and builds no graph of its own.
//!
//! **Every comparison keys on persistent pin identity**, never on a net name: a group's name is
//! carried for display and is dropped before any set is compared. [`compare`] reports the
//! terminals whose group differs and says, for each, which terminals joined it and which left.
//!
//! **Observing is read-only.** Nothing in this module takes `&mut Document` or `&mut Prototype`.
//! The only way to change wiring is an explicit [`lince_ecad::prototype::Command`] through
//! [`lince_ecad::prototype::Prototype::accept`], which is the guarded acceptance path; seeing an
//! incorrect connection therefore cannot edit the circuit.

use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ecad::kicad::sheet::{SheetFile, SheetGraph, flatten};
use lince_ecad::prototype::Prototype;
use lince_ecad::wiring;
use lince_ecad::{Design, Document, Id, Pin, Point};

use crate::driver::experiment::Which;

/// One connected group of terminals, by persistent pin identity.
pub type Group = BTreeSet<Pin>;

/// A partition of a design's terminals into connected groups.
///
/// `groups` is ordered by each group's smallest terminal identity, so two partitions of the same
/// design are compared by index deterministically. `names` holds the display name of the groups
/// that have one — a net label for the sheet, a conductor name for the bench — and is never used
/// to decide membership.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Partition {
    /// What the partition was built from, for the label beside it.
    pub source: &'static str,
    /// The connected groups, ordered by their smallest terminal.
    pub groups: Vec<Group>,
    /// Group index to display name, where the implementation carries one.
    pub names: BTreeMap<usize, String>,
    /// Terminals this implementation places in no group at all: a pin on no net, an unseated
    /// lead, a pad no copper reaches.
    pub loose: Vec<Pin>,
}

impl Partition {
    /// The group holding `pin`.
    pub fn group_of(&self, pin: Pin) -> Option<usize> {
        self.groups.iter().position(|g| g.contains(&pin))
    }

    /// The display name of the group holding `pin`.
    #[allow(dead_code, reason = "only tests use it; no caller yet")]
    pub fn name_of(&self, pin: Pin) -> Option<&str> {
        self.names.get(&self.group_of(pin)?).map(String::as_str)
    }

    /// The group holding `pin`, with its index and name.
    pub fn at(&self, pin: Pin) -> Option<Named<'_>> {
        let index = self.group_of(pin)?;
        Some(Named {
            index,
            name: self.names.get(&index).map(String::as_str),
            pins: &self.groups[index],
        })
    }

    /// Total grouped terminals.
    #[allow(dead_code, reason = "only tests use it; no caller yet")]
    pub fn terminals(&self) -> usize {
        self.groups.iter().map(BTreeSet::len).sum()
    }

    /// Every group as `NAME {J1.1, R1.1}`, in group order.
    pub fn text(&self, design: &Design) -> String {
        let mut out: Vec<String> = self
            .groups
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let pins: Vec<String> = g.iter().map(|&p| pin_text(design, p)).collect();
                match self.names.get(&i) {
                    Some(name) => format!("{name} {{{}}}", pins.join(", ")),
                    None => format!("{{{}}}", pins.join(", ")),
                }
            })
            .collect();
        for &p in &self.loose {
            out.push(format!("{} on nothing", pin_text(design, p)));
        }
        out.join(" · ")
    }

    /// Build from groups that each carry a display name, ordering them canonically and dropping
    /// the empty ones a layout's unoccupied conductors leave behind.
    fn from_named(
        source: &'static str,
        mut groups: Vec<(Group, Option<String>)>,
        loose: Vec<Pin>,
    ) -> Self {
        groups.retain(|(g, _)| !g.is_empty());
        groups.sort_by(|a, b| a.0.first().cmp(&b.0.first()));
        let names = groups
            .iter()
            .enumerate()
            .filter_map(|(i, (_, n))| n.clone().map(|n| (i, n)))
            .collect();
        let mut loose = loose;
        loose.sort_unstable();
        loose.dedup();
        Self {
            source,
            groups: groups.into_iter().map(|(g, _)| g).collect(),
            names,
            loose,
        }
    }
}

/// A group with its index and the name its implementation gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Named<'a> {
    /// The group's index in its partition.
    pub index: usize,
    /// The display name, where the implementation carries one.
    pub name: Option<&'a str>,
    /// The terminals on it.
    pub pins: &'a Group,
}

/// A terminal as the schematic names it: `J1.2`, the instance label and the symbol pin.
pub fn pin_text(design: &Design, pin: Pin) -> String {
    match design
        .instances
        .get(&pin.instance)
        .and_then(|i| Some((i, design.parts.get(&i.part)?.terminals.get(&pin.terminal)?)))
    {
        Some((instance, terminal)) => format!("{}.{}", instance.label, terminal.pin),
        None => format!("instance {} terminal {}", pin.instance, pin.terminal),
    }
}

/// Every terminal the design declares, in identity order.
pub fn terminals(design: &Design) -> Vec<Pin> {
    let mut out = Vec::new();
    for (&instance, i) in &design.instances {
        let Some(part) = design.parts.get(&i.part) else {
            continue;
        };
        for &terminal in part.terminals.keys() {
            out.push(Pin { instance, terminal });
        }
    }
    out
}

/// The **intended** partition of a schema 2 document: the groups its nets declare, with the net
/// label carried for display. A terminal on no net is loose, which is how a dangling end stays
/// visible instead of being folded into a neighbour.
pub fn sheet_partition(document: &Document) -> Partition {
    let design = document.design();
    let groups: Vec<(Group, Option<String>)> = design
        .nets
        .values()
        .map(|n| (n.pins.clone(), Some(n.name.clone())))
        .collect();
    let on_a_net: BTreeSet<Pin> = design
        .nets
        .values()
        .flat_map(|n| n.pins.iter().copied())
        .collect();
    let loose = terminals(design)
        .into_iter()
        .filter(|p| !on_a_net.contains(p))
        .collect();
    Partition::from_named("As drawn", groups, loose)
}

/// The **intended** partition of a KiCad hierarchy, straight from the codec.
///
/// The sheet graph is built by [`lince_ecad::kicad::sheet`] from pin anchors, junctions, labels
/// and hierarchy; this is the binding, not a second graph builder. Its identity is
/// [`lince_ecad::kicad::sheet::PinId`] — the sheet instance path, the symbol UUID and the pin
/// number — so a caller that also holds a schema 2 document maps the two identity spaces itself
/// rather than having one guessed here.
#[allow(dead_code, reason = "no caller yet, not even a test")]
pub fn sheet_graph(files: &BTreeMap<String, SheetFile>, root: &str) -> Result<SheetGraph, String> {
    flatten(files, root)
}

/// The **realized** partition: occupied holes and conductive paths alone.
///
/// It comes from [`lince_ecad::wiring::partitions`], the one reader that builds all three graphs,
/// so this driver no longer derives a second realized graph of its own. Jumper ends are not
/// component terminals and never appear; a lead in no hole is loose. No intended net name takes
/// part: each group is labelled by the conductor it actually sits on, recovered from the
/// prototype's topology for display only.
pub fn strip_partition(document: &Document, prototype: &Prototype) -> Result<Partition, String> {
    let groups = wiring::partitions(document, prototype)?.realized;
    let topology = prototype.topology(document)?;
    let conductor = |g: &Group| {
        let hole = topology.pin_hole.get(g.first()?)?;
        Some(
            topology
                .nets
                .get(topology.hole_net.get(hole)?)?
                .name
                .clone(),
        )
    };
    let named = groups.into_iter().map(|g| {
        let name = conductor(&g);
        (g, name)
    });
    let placed: BTreeSet<Pin> = topology.pin_hole.keys().copied().collect();
    let loose = terminals(document.design())
        .into_iter()
        .filter(|p| !placed.contains(p))
        .collect();
    Ok(Partition::from_named("As wired", named.collect(), loose))
}

/// The **routed** partition: copper islands alone.
///
/// Also from [`lince_ecad::wiring::partitions`], which joins two lands only where copper actually
/// touches on a shared layer. A design with no copper authored has no routed partition at all —
/// that is `None` from the reader and an explicit refusal here, never an empty one silently shown
/// beside the other two. A net routed in two pieces becomes two groups, which is the difference an
/// As-routed run must show rather than hide.
pub fn routed_partition(document: &Document, prototype: &Prototype) -> Result<Partition, String> {
    let groups = wiring::partitions(document, prototype)?
        .routed
        .ok_or("no copper is authored on this design, so there is nothing to extract As routed")?;
    let named = groups
        .into_iter()
        .enumerate()
        .map(|(i, g)| (g, Some(format!("copper island {}", i + 1))))
        .collect();
    let on_copper: BTreeSet<Pin> = document
        .design()
        .board
        .copper
        .values()
        .flat_map(|c| document.design().nets.get(&c.net))
        .flat_map(|n| n.pins.iter().copied())
        .collect();
    let loose = terminals(document.design())
        .into_iter()
        .filter(|p| !on_copper.contains(p))
        .collect();
    Ok(Partition::from_named("As routed", named, loose))
}

/// Two displayed wire segments that cross on the page.
///
/// A crossing is a drawing fact, not an electrical one: the two nets are joined only where they
/// already share a terminal. This is what lets a sheet show wires over one another without a
/// junction and still report the right partition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crossing {
    /// The two wires, by their identities in the design.
    pub wires: [Id; 2],
    /// Where they cross, in nanometres.
    pub at: Point,
    /// Whether the nets they carry are in fact one group.
    pub joined: bool,
}

/// Where two straight segments cross, strictly inside both, in nanometres.
fn intersection(a: [Point; 2], b: [Point; 2]) -> Option<Point> {
    let f = |p: Point| [p[0] as f64, p[1] as f64];
    let ([p, q], [r, s]) = ([f(a[0]), f(a[1])], [f(b[0]), f(b[1])]);
    let d = (q[0] - p[0]) * (s[1] - r[1]) - (q[1] - p[1]) * (s[0] - r[0]);
    if d == 0.0 {
        return None;
    }
    let t = ((r[0] - p[0]) * (s[1] - r[1]) - (r[1] - p[1]) * (s[0] - r[0])) / d;
    let u = ((r[0] - p[0]) * (q[1] - p[1]) - (r[1] - p[1]) * (q[0] - p[0])) / d;
    ((0.0..1.0).contains(&t) && t > 0.0 && (0.0..1.0).contains(&u) && u > 0.0).then(|| {
        [
            (p[0] + t * (q[0] - p[0])).round() as i64,
            (p[1] + t * (q[1] - p[1])).round() as i64,
        ]
    })
}

/// Every pair of displayed wire segments that cross without a junction, and whether the nets they
/// carry are nevertheless one group.
pub fn wire_crossings(design: &Design) -> Vec<Crossing> {
    let wires: Vec<_> = design.wires.iter().collect();
    let mut out = Vec::new();
    for (i, &(&ia, a)) in wires.iter().enumerate() {
        for &(&ib, b) in &wires[i + 1..] {
            for sa in a.path.windows(2) {
                for sb in b.path.windows(2) {
                    let Some(at) = intersection([sa[0], sa[1]], [sb[0], sb[1]]) else {
                        continue;
                    };
                    let shared = design
                        .nets
                        .get(&a.net)
                        .zip(design.nets.get(&b.net))
                        .is_some_and(|(x, y)| x.pins.intersection(&y.pins).next().is_some());
                    out.push(Crossing {
                        wires: [ia, ib],
                        at,
                        joined: a.net == b.net || shared,
                    });
                }
            }
        }
    }
    out
}

/// One terminal whose group differs between two partitions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Divergence {
    /// The terminal, which is the identity of the discrepancy.
    pub pin: Pin,
    /// Its group in the first partition.
    pub intended: Option<usize>,
    /// Its group in the second.
    pub realized: Option<usize>,
    /// Terminals on its realized group that its intended group does not hold: a short.
    pub joined: Group,
    /// Terminals its intended group holds that its realized group does not: a missing link.
    pub missing: Group,
}

/// How a realized partition differs from an intended one, **by persistent pin identity**.
///
/// Both partitions are reduced to the set of terminals each group holds before anything is
/// compared, so a renamed net is not a difference and an identically named one is not an
/// agreement. A terminal with the same neighbours in both is not reported.
pub fn compare(intended: &Partition, realized: &Partition) -> Vec<Divergence> {
    let mut pins: Vec<Pin> = intended
        .groups
        .iter()
        .flatten()
        .chain(realized.groups.iter().flatten())
        .chain(intended.loose.iter())
        .chain(realized.loose.iter())
        .copied()
        .collect();
    pins.sort_unstable();
    pins.dedup();
    let empty = Group::new();
    let mut out = Vec::new();
    for pin in pins {
        let a = intended.at(pin);
        let b = realized.at(pin);
        let left = a.map_or(&empty, |n| n.pins);
        let right = b.map_or(&empty, |n| n.pins);
        if left == right {
            continue;
        }
        out.push(Divergence {
            pin,
            intended: a.map(|n| n.index),
            realized: b.map(|n| n.index),
            joined: right.difference(left).copied().collect(),
            missing: left.difference(right).copied().collect(),
        });
    }
    out
}

/// Both sockets of a selected discrepancy: every terminal the finding names, in identity order.
///
/// Ailuros 10 requires a selected discrepancy to trace to **both** sockets, so a finding with two
/// ends returns two pins and a short across three returns three. The finding is read, never
/// repaired: this returns terminals, not an edit. Where the comparison that produced the finding
/// is still to hand, prefer [`traced_endpoints`], which resolves each end through
/// [`wiring::Comparison::trace`] and therefore carries its contact too.
#[allow(dead_code, reason = "only tests use it; no caller yet")]
pub fn discrepancy_endpoints(finding: &wiring::Finding) -> Vec<Pin> {
    let mut pins: Vec<Pin> = finding.locations.iter().map(|l| l.pin).collect();
    pins.sort_unstable();
    pins.dedup();
    pins
}

/// The same endpoints, resolved through the comparison that produced the finding.
///
/// [`wiring::Comparison::trace`] looks each end up in the comparison's own pin table, so the
/// location returned is the one the comparison recorded rather than a copy carried in the finding.
pub fn traced_endpoints(comparison: &wiring::Comparison, finding: &wiring::Finding) -> Vec<Pin> {
    let mut pins: Vec<Pin> = comparison
        .trace(finding)
        .into_iter()
        .map(|l| l.pin)
        .collect();
    pins.sort_unstable();
    pins.dedup();
    pins
}

/// The contacts a discrepancy's terminals sit on, in the same order as [`traced_endpoints`];
/// `None` where the lead is in no hole at all.
pub fn discrepancy_contacts(
    comparison: &wiring::Comparison,
    finding: &wiring::Finding,
) -> Vec<(Pin, Option<String>)> {
    let mut out: Vec<(Pin, Option<String>)> = comparison
        .trace(finding)
        .into_iter()
        .map(|l| (l.pin, l.contact))
        .collect();
    out.sort_by_key(|(p, _)| *p);
    out.dedup_by_key(|(p, _)| *p);
    out
}

/// What selecting one terminal shows: its **intended net** and its **actual strip**, separately.
///
/// The two readings are returned side by side and are never reconciled. Ailuros 10's first bullet
/// asks for exactly this: "Selecting a terminal highlights its intended net and actual strip
/// separately. Allow observing an incorrect connection without silently editing the circuit."
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    /// The selected terminal.
    pub pin: Pin,
    /// Its intended group: the index, the net name and the terminals on it.
    pub intended: Option<(usize, Option<String>, Group)>,
    /// Its actual group, in whatever implementation was selected.
    pub realized: Option<(usize, Option<String>, Group)>,
}

impl Reading {
    /// Whether the two implementations hold the same terminals on this one.
    pub fn agree(&self) -> bool {
        let pins =
            |x: &Option<(usize, Option<String>, Group)>| x.as_ref().map(|(_, _, g)| g.clone());
        pins(&self.intended) == pins(&self.realized)
    }

    /// The two readings as two separately labelled lines.
    pub fn lines(&self, design: &Design) -> [String; 2] {
        let show = |which: &str, x: &Option<(usize, Option<String>, Group)>| match x {
            Some((_, name, pins)) => {
                let pins: Vec<String> = pins.iter().map(|&p| pin_text(design, p)).collect();
                format!(
                    "{which} {} · {}",
                    name.as_deref().unwrap_or("unnamed"),
                    pins.join(", ")
                )
            }
            None => format!("{which} none"),
        };
        [
            show("Intended net", &self.intended),
            show("Actual strip", &self.realized),
        ]
    }
}

/// Read one terminal against two partitions. Read-only by construction: it takes neither
/// document nor prototype, only the two partitions already built from them.
pub fn read(intended: &Partition, realized: &Partition, pin: Pin) -> Reading {
    let take = |p: &Partition| {
        p.at(pin)
            .map(|n| (n.index, n.name.map(str::to_string), n.pins.clone()))
    };
    Reading {
        pin,
        intended: take(intended),
        realized: take(realized),
    }
}

/// The sheet, the prototype and the comparison between them, bound together for one session.
///
/// This is the binding Ailuros 10 asks for ("Bind `lince_ecad::Document`, `prototype` and
/// `wiring` to the session"). It owns the two editable sources and hands out partitions and
/// findings; it never edits either one, so every accessor takes `&self`.
#[derive(Debug)]
pub struct Bound {
    /// The sheet: the intended circuit.
    pub document: Document,
    /// The physical assembly: what actually touches.
    pub prototype: Prototype,
}

impl Bound {
    /// Bind a sheet and a prototype already pinned to it.
    pub fn new(document: Document, prototype: Prototype) -> Bound {
        Bound {
            document,
            prototype,
        }
    }

    /// All three partitions from one read of the sheet and the assembly.
    ///
    /// [`lince_ecad::wiring::partitions`] is the single builder; the groups come back keyed by
    /// [`Pin`] with no names at all, and the names below are recovered for display only.
    #[allow(dead_code, reason = "only tests use it; no caller yet")]
    pub fn partitions(&self) -> Result<wiring::Partitions, String> {
        wiring::partitions(&self.document, &self.prototype)
    }

    /// The intended partition.
    pub fn intended(&self) -> Partition {
        sheet_partition(&self.document)
    }

    /// The realized partition.
    pub fn realized(&self) -> Result<Partition, String> {
        strip_partition(&self.document, &self.prototype)
    }

    /// The routed partition, or why there is none.
    pub fn routed(&self) -> Result<Partition, String> {
        routed_partition(&self.document, &self.prototype)
    }

    /// The partition of the selected implementation.
    pub fn partition(&self, which: Which) -> Result<Partition, String> {
        match which {
            Which::AsDrawn => Ok(self.intended()),
            Which::AsWired => self.realized(),
            Which::AsRouted => self.routed(),
        }
    }

    /// The read-only comparison of the sheet with the assembly.
    ///
    /// [`wiring::Comparison::inspect`] is the existing reader; the permission argument is `true`
    /// because a session that holds both sources already granted the read, and it is passed
    /// explicitly rather than assumed inside this module.
    pub fn comparison(&self) -> Result<wiring::Comparison, String> {
        wiring::Comparison::inspect(&self.document, &self.prototype, true)
    }

    /// The terminal seated at a named contact.
    pub fn at_contact(&self, hole: &str) -> Result<Pin, String> {
        let topology = self.prototype.topology(&self.document)?;
        topology
            .pin_hole
            .iter()
            .find_map(|(&pin, h)| (h == hole).then_some(pin))
            .ok_or_else(|| format!("no lead is seated at {hole}"))
    }

    /// Both readings of one terminal, against the selected implementation.
    pub fn read(&self, which: Which, pin: Pin) -> Result<Reading, String> {
        Ok(read(&self.intended(), &self.partition(which)?, pin))
    }
}

/// The selection as the project session names it: an occurrence port of the Electronics
/// discipline.
///
/// A schema 2 document carries no KiCad symbol UUID, so [`ObjectKey::SheetPin`] cannot be filled
/// without inventing one. [`ObjectKey::Port`] is the identity that fits what this document does
/// have — the occurrence and the terminal its symbol declares — and it is the cross-editor
/// terminal identity of Ailuros 02. A KiCad-sourced design uses `SheetPin` instead, keyed on the
/// UUID the codec preserved.
pub fn object_ref(project: &ProjectId, design: &Design, pin: Pin) -> ObjectRef {
    let (occurrence, port) = match design
        .instances
        .get(&pin.instance)
        .and_then(|i| Some((i, design.parts.get(&i.part)?.terminals.get(&pin.terminal)?)))
    {
        Some((instance, terminal)) => (instance.label.clone(), terminal.pin.clone()),
        None => (
            format!("instance-{}", pin.instance),
            format!("terminal-{}", pin.terminal),
        ),
    };
    ObjectRef {
        project: project.clone(),
        occurrence: Vec::new(),
        discipline: Discipline::Electronics,
        key: ObjectKey::Port { occurrence, port },
    }
}

/// The selection as the project session names a physical contact: a hole of the Bench
/// discipline's layout.
pub fn contact_ref(project: &ProjectId, hole: &str) -> ObjectRef {
    ObjectRef {
        project: project.clone(),
        occurrence: Vec::new(),
        discipline: Discipline::Bench,
        key: ObjectKey::Contact {
            hole: hole.to_string(),
        },
    }
}
