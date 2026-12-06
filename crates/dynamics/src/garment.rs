//! An attached garment (stage 177; contract 21's 21.T09 and 21.W05 subset; D21.9 cloth and
//! strands, D18.6 an interactive deformable tier).
//!
//! **The selected method** is [`METHOD`], `garment-warp-weft/1`: a woven panel as a lumped
//! warp–weft–shear network with physical units. It has an areal density in kg/m², line
//! stiffnesses in N/m, a flat rectangular rest shape, mass-proportional damping in 1/s, floor and
//! sphere contacts, and an explicit map from its top nodes to links of stage 142's articulated
//! chain ([`Attachment`]). There are two tiers over the same model:
//!
//! - [`Tier::Interactive`]: small-step XPBD, D18.6's position-based tier. Each substep runs one
//!   Gauss–Seidel pass of compliant distance constraints (compliance 1/k) and contact projection,
//!   on the CPU within a per-frame projection budget.
//! - [`Tier::Validated`]: backward Euler on the same network's energy. Each step is minimised by
//!   Newton's method with exact spring Hessians projected to positive semi-definite, a
//!   Jacobi-preconditioned conjugate-gradient solve, a backtracking line search and penalty
//!   contacts. Its static drape is the network's exact equilibrium, to its force tolerance.
//!
//! **The independent reference** is the closed-form drape of a uniform panel hung from a straight
//! top edge without shear stiffness: the vertical displacement at depth `y` below the edge is
//! `ρ·g·(H·y − y²/2) / Y_warp`, and the panel does not move sideways. With lumped node masses
//! (half at the bottom row) the network's equilibrium equals it at every node. The derivation
//! never calls either solver. Each tier is compared with the same reference, the time step is
//! swept, and the two tiers are compared with each other where shear makes the closed form
//! inapplicable.
//!
//! **Bending** is not modelled: a hanging panel's reference drape is flat, so bending carries no
//! load there. Folds, wrinkles and self-contact are outside the method.

use std::fmt;
use std::time::Instant;

use crate::articulation::GRAVITY;

/// A method's published card: version, covered inputs and conditions, the independent
/// reference, and the error and resource bounds it was validated within.
#[derive(Clone, Copy, Debug)]
pub struct Card {
    pub id: &'static str,
    pub version: u32,
    pub inputs: &'static str,
    pub conditions: &'static str,
    pub reference: &'static str,
    pub error: &'static str,
    pub resources: &'static str,
    pub unsupported: &'static [&'static str],
}

/// Stage 177's selected method.
pub const METHOD: Card = Card {
    id: "garment-warp-weft",
    version: 1,
    inputs: "rectangular panel 2–32 × 2–32 nodes, 0.01–4 m a side; density 0.01–5 kg/m²; warp and \
             weft 0.1–10 000 N/m; shear 0 or 0.1–10 000 N/m; damping 0–100 1/s; top nodes \
             attached to links of a mapped stage-142 chain; floor and sphere contacts",
    conditions: "small strain (warp strain under 0.2 at equilibrium); the closed form needs zero \
                 shear, a straight horizontal top edge fully attached, a resting rig and no contact",
    reference: "closed-form drape of a hanging panel, u(y) = ρ·g·(H·y − y²/2)/Y_warp, exact at \
                the nodes of the lumped network",
    error: "validated tier: every node within 1 µm + 0.01 % of the bottom sag; interactive tier \
            (≥ 20 substeps at 60 Hz): within 3 % of the bottom sag; the tiers agree within 5 % of \
            the shear-free sag with shear; contact penetration under 1 µm (interactive) or the \
            penalty's weight/stiffness (validated)",
    resources: "at most 1024 nodes; interactive tier at most 16 384 constraint projections a \
                1/60 s frame; validated tier at most 50 Newton iterations a step and 4 × unknowns \
                CG iterations a solve",
    unsupported: &[
        "bending, folds and wrinkles",
        "self-contact",
        "friction",
        "anisotropic shear coupling (Poisson)",
        "the closed form with shear or a moving rig",
    ],
};

/// The penalty stiffness of the validated tier's contacts, N/m per node.
pub const PENALTY: f64 = 1e4;
/// The most nodes a garment holds.
pub const MAX_NODES: usize = 1024;
/// The validated tier's force tolerance, N.
const FORCE_TOLERANCE: f64 = 1e-10;

/// Physical properties of the panel, SI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// Areal density, kg/m².
    pub density: f64,
    /// Line stiffness along the warp (down the panel), N/m.
    pub warp: f64,
    /// Line stiffness along the weft (across the panel), N/m.
    pub weft: f64,
    /// Line stiffness of the diagonals, N/m; zero leaves them out.
    pub shear: f64,
    /// Mass-proportional damping, 1/s.
    pub damping: f64,
}

/// A top node held at a point of a chain link: `along` its length from its hinge, plus an
/// offset given in the rig's space at rest, turned with the link.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attachment {
    pub node: usize,
    pub link: usize,
    pub along: f64,
    pub offset: [f64; 3],
}

/// What the panel touches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Collider {
    /// The plane y = height, solid below.
    Floor {
        height: f64,
    },
    Sphere {
        center: [f64; 3],
        radius: f64,
    },
}

/// The authored garment: a rectangular panel, its material, its map to the rig and its colliders.
/// Node `(i, j)` (column `i`, row `j` from the top) is number `j·columns + i`; at rest it stands
/// at `origin + (i·width/(columns−1), −j·height/(rows−1), 0)` in the rig's space.
#[derive(Clone, Debug, PartialEq)]
pub struct Garment {
    pub name: String,
    pub columns: usize,
    pub rows: usize,
    pub width: f64,
    pub height: f64,
    pub origin: [f64; 3],
    pub material: Material,
    pub attachments: Vec<Attachment>,
    pub colliders: Vec<Collider>,
}

/// Why a garment, a pose or a run is refused.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    Grid(&'static str),
    Material(&'static str),
    Attachment {
        node: usize,
        why: &'static str,
    },
    Collider(&'static str),
    Rig(&'static str),
    Quota(&'static str),
    /// The validated tier's Newton iteration did not reach its tolerance.
    NonConverged,
    Format {
        line: usize,
        why: &'static str,
    },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Grid(why) => write!(f, "grid: {why}"),
            Refusal::Material(why) => write!(f, "material: {why}"),
            Refusal::Attachment { node, why } => write!(f, "attachment of node {node}: {why}"),
            Refusal::Collider(why) => write!(f, "collider: {why}"),
            Refusal::Rig(why) => write!(f, "rig: {why}"),
            Refusal::Quota(why) => write!(f, "quota: {why}"),
            Refusal::NonConverged => write!(f, "the validated step did not converge"),
            Refusal::Format { line, why } => write!(f, "line {line}: {why}"),
        }
    }
}

impl std::error::Error for Refusal {}

type V3 = [f64; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}

/// One distance element of the network: its nodes, rest length and stiffness (N/m).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub a: usize,
    pub b: usize,
    pub rest: f64,
    pub stiffness: f64,
}

impl Garment {
    pub fn nodes(&self) -> usize {
        self.columns.saturating_mul(self.rows)
    }
    fn dx(&self) -> f64 {
        self.width / self.columns.saturating_sub(1).max(1) as f64
    }
    fn dy(&self) -> f64 {
        self.height / self.rows.saturating_sub(1).max(1) as f64
    }
    /// Node `n`'s rest position in the rig's space.
    pub fn rest(&self, n: usize) -> V3 {
        let (i, j) = (n % self.columns, n / self.columns);
        [
            self.origin[0] + i as f64 * self.dx(),
            self.origin[1] - j as f64 * self.dy(),
            self.origin[2],
        ]
    }
    /// Node `n`'s lumped mass: its share of the panel's area times the density.
    pub fn mass(&self, n: usize) -> f64 {
        let (i, j) = (n % self.columns, n / self.columns);
        let share = |k: usize, last: usize| if k == 0 || k == last { 0.5 } else { 1. };
        self.material.density
            * self.dx()
            * share(i, self.columns.saturating_sub(1))
            * self.dy()
            * share(j, self.rows.saturating_sub(1))
    }
    /// The network: warp elements row by row from the top, then weft, then (with shear) the
    /// diagonals. Each warp or weft element carries the line stiffness of its strip of panel.
    pub fn springs(&self) -> Vec<Spring> {
        let (c, r) = (self.columns, self.rows);
        let (c1, r1) = (c.saturating_sub(1), r.saturating_sub(1));
        let (dx, dy) = (self.dx(), self.dy());
        let share = |k: usize, last: usize| if k == 0 || k == last { 0.5 } else { 1. };
        let mut out = Vec::new();
        for j in 0..r1 {
            for i in 0..c {
                out.push(Spring {
                    a: j * c + i,
                    b: (j + 1) * c + i,
                    rest: dy,
                    stiffness: self.material.warp * dx * share(i, c1) / dy,
                });
            }
        }
        for j in 0..r {
            for i in 0..c1 {
                out.push(Spring {
                    a: j * c + i,
                    b: j * c + i + 1,
                    rest: dx,
                    stiffness: self.material.weft * dy * share(j, r1) / dx,
                });
            }
        }
        if self.material.shear > 0. {
            let diagonal = (dx * dx + dy * dy).sqrt();
            for j in 0..r1 {
                for i in 0..c1 {
                    for (a, b) in [
                        (j * c + i, (j + 1) * c + i + 1),
                        (j * c + i + 1, (j + 1) * c + i),
                    ] {
                        out.push(Spring {
                            a,
                            b,
                            rest: diagonal,
                            stiffness: self.material.shear,
                        });
                    }
                }
            }
        }
        out
    }

    /// Checks the garment against the method's envelope and the chain at rest (`rest`: the
    /// chain's hinges and tip, as [`crate::articulation::Chain::points`] gives them). Every
    /// attachment's point at rest must be its node's rest position within 1 µm.
    pub fn validate(&self, rest: &[[f64; 2]]) -> Result<(), Refusal> {
        if !(2..=32).contains(&self.columns) || !(2..=32).contains(&self.rows) {
            return Err(Refusal::Grid("2 to 32 columns and rows"));
        }
        if self.nodes() > MAX_NODES {
            return Err(Refusal::Quota("too many nodes"));
        }
        let side = |v: f64| v.is_finite() && (0.01..=4.).contains(&v);
        if !side(self.width) || !side(self.height) || !self.origin.iter().all(|v| v.is_finite()) {
            return Err(Refusal::Grid("sides of 0.01 to 4 m and a finite origin"));
        }
        let m = &self.material;
        let line = |v: f64| v.is_finite() && (0.1..=10_000.).contains(&v);
        if !(m.density.is_finite() && (0.01..=5.).contains(&m.density)) {
            return Err(Refusal::Material("density 0.01 to 5 kg/m²"));
        }
        if !line(m.warp) || !line(m.weft) || !(m.shear == 0. || line(m.shear)) {
            return Err(Refusal::Material("line stiffness 0.1 to 10 000 N/m"));
        }
        if !(m.damping.is_finite() && (0.0..=100.).contains(&m.damping)) {
            return Err(Refusal::Material("damping 0 to 100 1/s"));
        }
        for c in &self.colliders {
            let ok = match *c {
                Collider::Floor { height } => height.is_finite(),
                Collider::Sphere { center, radius } => {
                    center.iter().all(|v| v.is_finite()) && radius.is_finite() && radius > 0.
                }
            };
            if !ok {
                return Err(Refusal::Collider("finite plane or positive sphere"));
            }
        }
        if rest.len() < 2 || !rest.iter().flatten().all(|v| v.is_finite()) {
            return Err(Refusal::Rig("a chain of at least one link"));
        }
        if self.attachments.is_empty() {
            return Err(Refusal::Attachment {
                node: 0,
                why: "a garment needs at least one attached node",
            });
        }
        let mut held = vec![false; self.nodes()];
        for a in &self.attachments {
            let refuse = |why| Refusal::Attachment { node: a.node, why };
            if a.node >= self.nodes() {
                return Err(refuse("no such node"));
            }
            if std::mem::replace(&mut held[a.node], true) {
                return Err(refuse("attached twice"));
            }
            if a.link + 1 >= rest.len() {
                return Err(refuse("no such link"));
            }
            if !(a.along.is_finite() && (0.0..=1.).contains(&a.along))
                || !a.offset.iter().all(|v| v.is_finite())
            {
                return Err(refuse("along 0 to 1 and a finite offset"));
            }
            let at = target(a, rest, rest)?;
            if norm(sub(at, self.rest(a.node))) > 1e-6 {
                return Err(refuse("its point at rest is not its node's rest position"));
            }
        }
        Ok(())
    }

    /// The vertical displacement the closed form gives at depth `y` below the top edge, metres;
    /// `None` where the closed form does not apply (shear, a partly attached or sloping top
    /// edge, or contact).
    pub fn reference_drop(&self, y: f64) -> Option<f64> {
        let top_attached = (0..self.columns).all(|i| self.attachments.iter().any(|a| a.node == i));
        if self.material.shear != 0.
            || !top_attached
            || self.attachments.len() != self.columns
            || !self.colliders.is_empty()
        {
            return None;
        }
        let m = &self.material;
        Some(m.density * GRAVITY * (self.height * y - 0.5 * y * y) / m.warp)
    }

    /// The text form, one item a line; every real in Rust's shortest round-trip form.
    pub fn save(&self) -> String {
        let m = &self.material;
        let mut out = format!(
            "garment/1 {}\ngrid {} {} {} {}\norigin {} {} {}\nmaterial {} {} {} {} {}\n",
            self.name,
            self.columns,
            self.rows,
            self.width,
            self.height,
            self.origin[0],
            self.origin[1],
            self.origin[2],
            m.density,
            m.warp,
            m.weft,
            m.shear,
            m.damping
        );
        for a in &self.attachments {
            out.push_str(&format!(
                "attach {} {} {} {} {} {}\n",
                a.node, a.link, a.along, a.offset[0], a.offset[1], a.offset[2]
            ));
        }
        for c in &self.colliders {
            out.push_str(&match c {
                Collider::Floor { height } => format!("floor {height}\n"),
                Collider::Sphere { center, radius } => {
                    format!(
                        "sphere {} {} {} {radius}\n",
                        center[0], center[1], center[2]
                    )
                }
            });
        }
        out
    }

    /// Reads [`Garment::save`]'s form back; refuses a foreign or malformed line by its number.
    pub fn open(text: &str) -> Result<Garment, Refusal> {
        let mut lines = text.lines().enumerate();
        let (_, head) = lines.next().ok_or(Refusal::Format {
            line: 1,
            why: "empty",
        })?;
        let name = head.strip_prefix("garment/1 ").ok_or(Refusal::Format {
            line: 1,
            why: "not a garment/1 file",
        })?;
        let mut g = Garment {
            name: name.to_string(),
            columns: 0,
            rows: 0,
            width: 0.,
            height: 0.,
            origin: [0.; 3],
            material: Material {
                density: 0.,
                warp: 0.,
                weft: 0.,
                shear: 0.,
                damping: 0.,
            },
            attachments: Vec::new(),
            colliders: Vec::new(),
        };
        let mut seen = [false; 3];
        for (k, l) in lines {
            let line = k + 1;
            let bad = |why| Refusal::Format { line, why };
            let words: Vec<&str> = l.split_whitespace().collect();
            let Some((&word, rest)) = words.split_first() else {
                continue;
            };
            if rest.len() > 6 {
                return Err(bad("too many fields"));
            }
            let reals = |n: usize| -> Result<Vec<f64>, Refusal> {
                if rest.len() != n {
                    return Err(bad("wrong number of fields"));
                }
                rest.iter()
                    .map(|w| w.parse::<f64>().map_err(|_| bad("not a number")))
                    .collect()
            };
            let whole = |w: &str| w.parse::<usize>().map_err(|_| bad("not a whole number"));
            match word {
                "grid" => {
                    if rest.len() != 4 {
                        return Err(bad("wrong number of fields"));
                    }
                    g.columns = whole(rest[0])?;
                    g.rows = whole(rest[1])?;
                    g.width = rest[2].parse().map_err(|_| bad("not a number"))?;
                    g.height = rest[3].parse().map_err(|_| bad("not a number"))?;
                    seen[0] = true;
                }
                "origin" => {
                    let v = reals(3)?;
                    g.origin = [v[0], v[1], v[2]];
                    seen[1] = true;
                }
                "material" => {
                    let v = reals(5)?;
                    g.material = Material {
                        density: v[0],
                        warp: v[1],
                        weft: v[2],
                        shear: v[3],
                        damping: v[4],
                    };
                    seen[2] = true;
                }
                "attach" => {
                    if rest.len() != 6 {
                        return Err(bad("wrong number of fields"));
                    }
                    let real = |w: &str| w.parse::<f64>().map_err(|_| bad("not a number"));
                    g.attachments.push(Attachment {
                        node: whole(rest[0])?,
                        link: whole(rest[1])?,
                        along: real(rest[2])?,
                        offset: [real(rest[3])?, real(rest[4])?, real(rest[5])?],
                    });
                }
                "floor" => {
                    let v = reals(1)?;
                    g.colliders.push(Collider::Floor { height: v[0] });
                }
                "sphere" => {
                    let v = reals(4)?;
                    g.colliders.push(Collider::Sphere {
                        center: [v[0], v[1], v[2]],
                        radius: v[3],
                    });
                }
                _ => return Err(bad("unknown item")),
            }
            if g.attachments.len() > MAX_NODES || g.colliders.len() > 64 {
                return Err(bad("too many items"));
            }
        }
        if seen.contains(&false) {
            return Err(Refusal::Format {
                line: 1,
                why: "grid, origin and material are required",
            });
        }
        Ok(g)
    }
}

/// An attachment's point for the chain standing at `pose`, given its rest pose.
fn target(a: &Attachment, rest: &[[f64; 2]], pose: &[[f64; 2]]) -> Result<V3, Refusal> {
    if a.link + 1 >= pose.len() || pose.len() != rest.len() {
        return Err(Refusal::Rig("the pose has another number of links"));
    }
    let angle = |p: &[[f64; 2]]| {
        let (s, e) = (p[a.link], p[a.link + 1]);
        (e[1] - s[1]).atan2(e[0] - s[0])
    };
    let turn = angle(pose) - angle(rest);
    let (s, e) = (pose[a.link], pose[a.link + 1]);
    let (sin, cos) = turn.sin_cos();
    let o = a.offset;
    let at = [
        s[0] + a.along * (e[0] - s[0]) + cos * o[0] - sin * o[1],
        s[1] + a.along * (e[1] - s[1]) + sin * o[0] + cos * o[1],
        o[2],
    ];
    if at.iter().all(|v| v.is_finite()) {
        Ok(at)
    } else {
        Err(Refusal::Rig("a non-finite pose"))
    }
}

/// Which solver advances the garment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Interactive,
    Validated,
}

impl Tier {
    pub fn name(self) -> &'static str {
        match self {
            Tier::Interactive => "interactive (XPBD)",
            Tier::Validated => "validated (implicit Newton)",
        }
    }
}

/// A run's admitted resources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quota {
    pub frames: u64,
    /// Interactive tier: constraint projections a frame.
    pub projections: u64,
    /// Validated tier: Newton iterations a step.
    pub newton: u32,
}

impl Default for Quota {
    fn default() -> Self {
        Self {
            frames: 36_000,
            projections: 16_384,
            newton: 50,
        }
    }
}

/// Why a run ended before it was asked to. The state reached is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Cancelled { frame: u64 },
}

/// The work a run did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub frames: u64,
    pub steps: u64,
    pub projections: u64,
    pub newton: u64,
    pub cg: u64,
}

/// A garment on a chain: its nodes, velocities and solver.
#[derive(Clone, Debug)]
pub struct Sim {
    garment: Garment,
    rest_pose: Vec<[f64; 2]>,
    pose: Vec<[f64; 2]>,
    tier: Tier,
    substeps: u32,
    springs: Vec<Spring>,
    mass: Vec<f64>,
    /// The attachment holding each node, if any.
    held: Vec<Option<usize>>,
    x: Vec<V3>,
    v: Vec<V3>,
    work: Work,
    wall_ns: u128,
}

impl Sim {
    /// The garment at rest on the chain standing at its rest pose `rest` (hinges and tip), on
    /// `tier`, with `substeps` steps per frame.
    pub fn new(
        garment: &Garment,
        rest: &[[f64; 2]],
        tier: Tier,
        substeps: u32,
    ) -> Result<Sim, Refusal> {
        garment.validate(rest)?;
        if !(1..=256).contains(&substeps) {
            return Err(Refusal::Quota("1 to 256 substeps"));
        }
        let n = garment.nodes();
        let mut held = vec![None; n];
        for (k, a) in garment.attachments.iter().enumerate() {
            held[a.node] = Some(k);
        }
        Ok(Sim {
            garment: garment.clone(),
            rest_pose: rest.to_vec(),
            pose: rest.to_vec(),
            tier,
            substeps,
            springs: garment.springs(),
            mass: (0..n).map(|k| garment.mass(k)).collect(),
            held,
            x: (0..n).map(|k| garment.rest(k)).collect(),
            v: vec![[0.; 3]; n],
            work: Work::default(),
            wall_ns: 0,
        })
    }

    pub fn garment(&self) -> &Garment {
        &self.garment
    }
    pub fn tier(&self) -> Tier {
        self.tier
    }
    pub fn positions(&self) -> &[V3] {
        &self.x
    }
    pub fn work(&self) -> Work {
        self.work
    }
    /// Wall time spent advancing, ns.
    pub fn wall_ns(&self) -> u128 {
        self.wall_ns
    }

    /// The mean vertical drop of the bottom row from its rest height, metres.
    pub fn bottom_drop(&self) -> f64 {
        let g = &self.garment;
        let first = (g.rows - 1) * g.columns;
        (first..g.nodes())
            .map(|n| g.rest(n)[1] - self.x[n][1])
            .sum::<f64>()
            / g.columns as f64
    }

    /// The largest distance of any node from the closed form's position; `None` where it does
    /// not apply.
    pub fn reference_error(&self) -> Option<f64> {
        let g = &self.garment;
        let mut worst = 0_f64;
        for n in 0..g.nodes() {
            let rest = g.rest(n);
            let drop = g.reference_drop(g.origin[1] - rest[1])?;
            let expected = [rest[0], rest[1] - drop, rest[2]];
            worst = worst.max(norm(sub(self.x[n], expected)));
        }
        Some(worst)
    }

    /// The largest distance of a held node from its attachment's point (constraint error).
    pub fn attachment_error(&self) -> f64 {
        self.garment
            .attachments
            .iter()
            .filter_map(|a| target(a, &self.rest_pose, &self.pose).ok().map(|t| (a, t)))
            .map(|(a, t)| norm(sub(self.x[a.node], t)))
            .fold(0., f64::max)
    }

    /// The deepest any node stands inside a collider, metres.
    pub fn penetration(&self) -> f64 {
        let mut worst = 0_f64;
        for p in &self.x {
            for c in &self.garment.colliders {
                worst = worst.max(depth(c, *p).map_or(0., |(d, _)| d));
            }
        }
        worst
    }

    /// The largest strain of any element of the network.
    pub fn max_strain(&self) -> f64 {
        self.springs
            .iter()
            .map(|s| (norm(sub(self.x[s.a], self.x[s.b])) - s.rest).abs() / s.rest)
            .fold(0., f64::max)
    }

    /// A replay fingerprint of the positions and velocities (FNV-1a over their bits).
    pub fn fingerprint(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for value in self.x.iter().chain(&self.v).flatten() {
            for byte in value.to_bits().to_le_bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        hash
    }

    /// Advances one frame of `frame_s` seconds while the chain moves from its last pose to
    /// `pose` (its hinges and tip), within `quota`.
    pub fn frame(&mut self, pose: &[[f64; 2]], frame_s: f64, quota: Quota) -> Result<(), Refusal> {
        if pose.len() != self.rest_pose.len() || !pose.iter().flatten().all(|v| v.is_finite()) {
            return Err(Refusal::Rig("the pose has another number of links"));
        }
        if !(frame_s.is_finite() && frame_s > 0. && frame_s <= 0.1) {
            return Err(Refusal::Quota("a frame of up to 0.1 s"));
        }
        let start = Instant::now();
        let before: Vec<V3> = self.targets(&self.pose)?;
        let after: Vec<V3> = self.targets(pose)?;
        let h = frame_s / f64::from(self.substeps);
        let per_frame = (self.springs.len() as u64).saturating_mul(u64::from(self.substeps));
        if self.tier == Tier::Interactive && per_frame > quota.projections {
            return Err(Refusal::Quota("constraint projections a frame"));
        }
        let saved = (self.x.clone(), self.v.clone(), self.work);
        for k in 1..=self.substeps {
            let s = f64::from(k) / f64::from(self.substeps);
            let held: Vec<V3> = before
                .iter()
                .zip(&after)
                .map(|(&b, &a)| add(b, scale(sub(a, b), s)))
                .collect();
            let result = match self.tier {
                Tier::Interactive => {
                    self.xpbd(h, &held);
                    Ok(())
                }
                Tier::Validated => self.implicit(h, &held, quota),
            };
            if let Err(e) = result {
                (self.x, self.v, self.work) = saved;
                return Err(e);
            }
            self.work.steps = self.work.steps.saturating_add(1);
        }
        self.pose = pose.to_vec();
        self.work.frames = self.work.frames.saturating_add(1);
        self.wall_ns = self.wall_ns.saturating_add(start.elapsed().as_nanos());
        Ok(())
    }

    fn targets(&self, pose: &[[f64; 2]]) -> Result<Vec<V3>, Refusal> {
        self.garment
            .attachments
            .iter()
            .map(|a| target(a, &self.rest_pose, pose))
            .collect()
    }

    fn gravity_step(&mut self, h: f64) -> Vec<V3> {
        let damp = 1. / (1. + self.garment.material.damping * h);
        let mut predicted = self.x.clone();
        for n in 0..self.x.len() {
            if self.held[n].is_some() {
                continue;
            }
            // Damping acts on the velocity the node carried, before this step's gravity: damped
            // after it, a node at rest would fall only `damp` of g h² a step, and every tier would
            // settle under gravity scaled by 1/(1 + c h) (1/7 short at c = 10 1/s and h = 1/60 s).
            self.v[n] = scale(self.v[n], damp);
            self.v[n][1] -= GRAVITY * h;
            predicted[n] = add(self.x[n], scale(self.v[n], h));
        }
        predicted
    }

    fn finish(&mut self, h: f64, p: Vec<V3>, held: &[V3]) {
        for (k, a) in self.garment.attachments.iter().enumerate() {
            self.v[a.node] = scale(sub(held[k], self.x[a.node]), 1. / h);
        }
        for n in 0..p.len() {
            if self.held[n].is_none() {
                self.v[n] = scale(sub(p[n], self.x[n]), 1. / h);
            }
        }
        self.x = p;
        for (k, a) in self.garment.attachments.iter().enumerate() {
            self.x[a.node] = held[k];
        }
    }

    /// One XPBD substep: one Gauss–Seidel pass with the multipliers reset (small steps).
    fn xpbd(&mut self, h: f64, held: &[V3]) {
        let mut p = self.gravity_step(h);
        for (k, a) in self.garment.attachments.iter().enumerate() {
            p[a.node] = held[k];
        }
        let w: Vec<f64> = (0..p.len())
            .map(|n| {
                if self.held[n].is_some() {
                    0.
                } else {
                    1. / self.mass[n]
                }
            })
            .collect();
        for s in &self.springs {
            let d = sub(p[s.a], p[s.b]);
            let length = norm(d);
            let total = w[s.a] + w[s.b];
            if length < 1e-12 || total == 0. {
                continue;
            }
            let n = scale(d, 1. / length);
            let compliance = 1. / (s.stiffness * h * h);
            let lambda = -(length - s.rest) / (total + compliance);
            p[s.a] = add(p[s.a], scale(n, w[s.a] * lambda));
            p[s.b] = sub(p[s.b], scale(n, w[s.b] * lambda));
        }
        self.work.projections = self
            .work
            .projections
            .saturating_add(self.springs.len() as u64);
        for (n, q) in p.iter_mut().enumerate() {
            if self.held[n].is_some() {
                continue;
            }
            for c in &self.garment.colliders {
                if let Some((d, normal)) = depth(c, *q) {
                    *q = add(*q, scale(normal, d));
                }
            }
        }
        self.finish(h, p, held);
    }

    /// One backward-Euler step: minimise ½/h²·|y − x̂|²_M + E(y) by Newton's method.
    fn implicit(&mut self, h: f64, held: &[V3], quota: Quota) -> Result<(), Refusal> {
        let predicted = self.gravity_step(h);
        let mut y = predicted.clone();
        for (k, a) in self.garment.attachments.iter().enumerate() {
            y[a.node] = held[k];
        }
        let free: Vec<usize> = (0..y.len()).filter(|&n| self.held[n].is_none()).collect();
        let inertia: Vec<f64> = self.mass.iter().map(|m| m / (h * h)).collect();
        let mut converged = false;
        for _ in 0..quota.newton {
            self.work.newton = self.work.newton.saturating_add(1);
            let gradient = self.gradient(&y, &predicted, &inertia);
            let largest = free
                .iter()
                .map(|&n| gradient[n].iter().fold(0_f64, |m, g| m.max(g.abs())))
                .fold(0., f64::max);
            if largest <= FORCE_TOLERANCE {
                converged = true;
                break;
            }
            let blocks = self.hessian(&y, &inertia);
            let (direction, iterations) = blocks.solve(&free, &gradient);
            self.work.cg = self.work.cg.saturating_add(iterations);
            // Backtracking on the objective (Armijo).
            let phi0 = self.objective(&y, &predicted, &inertia);
            let slope: f64 = free.iter().map(|&n| dot(gradient[n], direction[n])).sum();
            let mut step = 1_f64;
            let mut accepted = false;
            for tries in 0..30 {
                let mut trial = y.clone();
                for &n in &free {
                    trial[n] = add(y[n], scale(direction[n], step));
                }
                // Near the answer the objective's change falls below its rounding: there the
                // full Newton step is taken on the gradient alone.
                let near = tries == 0 && largest < 1e-6;
                if near
                    || self.objective(&trial, &predicted, &inertia) <= phi0 + 1e-4 * step * slope
                {
                    y = trial;
                    accepted = true;
                    break;
                }
                step *= 0.5;
            }
            if !accepted {
                // At the floor of the objective's resolution: accept only if already balanced.
                converged = largest <= 1e3 * FORCE_TOLERANCE;
                break;
            }
        }
        if !converged {
            return Err(Refusal::NonConverged);
        }
        self.finish(h, y, held);
        Ok(())
    }

    fn objective(&self, y: &[V3], predicted: &[V3], inertia: &[f64]) -> f64 {
        let mut e = 0.;
        for n in 0..y.len() {
            if self.held[n].is_none() {
                let d = sub(y[n], predicted[n]);
                e += 0.5 * inertia[n] * dot(d, d);
                for c in &self.garment.colliders {
                    if let Some((depth, _)) = depth(c, y[n]) {
                        e += 0.5 * PENALTY * depth * depth;
                    }
                }
            }
        }
        for s in &self.springs {
            let stretch = norm(sub(y[s.a], y[s.b])) - s.rest;
            e += 0.5 * s.stiffness * stretch * stretch;
        }
        e
    }

    fn gradient(&self, y: &[V3], predicted: &[V3], inertia: &[f64]) -> Vec<V3> {
        let mut g: Vec<V3> = (0..y.len())
            .map(|n| scale(sub(y[n], predicted[n]), inertia[n]))
            .collect();
        for s in &self.springs {
            let d = sub(y[s.a], y[s.b]);
            let length = norm(d);
            if length < 1e-12 {
                continue;
            }
            let f = scale(d, s.stiffness * (length - s.rest) / length);
            g[s.a] = add(g[s.a], f);
            g[s.b] = sub(g[s.b], f);
        }
        for (n, gn) in g.iter_mut().enumerate() {
            for c in &self.garment.colliders {
                if let Some((depth, normal)) = depth(c, y[n]) {
                    *gn = sub(*gn, scale(normal, PENALTY * depth));
                }
            }
        }
        g
    }

    fn hessian(&self, y: &[V3], inertia: &[f64]) -> Hessian {
        let n = y.len();
        let mut diagonal: Vec<[[f64; 3]; 3]> = (0..n)
            .map(|k| {
                let m = inertia[k];
                [[m, 0., 0.], [0., m, 0.], [0., 0., m]]
            })
            .collect();
        for (k, d) in diagonal.iter_mut().enumerate() {
            for c in &self.garment.colliders {
                if let Some((_, normal)) = depth(c, y[k]) {
                    for (r, row) in d.iter_mut().enumerate() {
                        for (col, v) in row.iter_mut().enumerate() {
                            *v += PENALTY * normal[r] * normal[col];
                        }
                    }
                }
            }
        }
        let mut blocks = Vec::with_capacity(self.springs.len());
        for s in &self.springs {
            let d = sub(y[s.a], y[s.b]);
            let length = norm(d);
            let mut k = [[0_f64; 3]; 3];
            if length >= 1e-12 {
                let u = scale(d, 1. / length);
                let lateral = (1. - s.rest / length).max(0.);
                for (r, row) in k.iter_mut().enumerate() {
                    for (c, v) in row.iter_mut().enumerate() {
                        let identity = if r == c { 1. } else { 0. };
                        *v = s.stiffness * (u[r] * u[c] + lateral * (identity - u[r] * u[c]));
                    }
                }
            }
            for node in [s.a, s.b] {
                for (r, row) in diagonal[node].iter_mut().enumerate() {
                    for (c, v) in row.iter_mut().enumerate() {
                        *v += k[r][c];
                    }
                }
            }
            blocks.push(k);
        }
        Hessian {
            diagonal,
            springs: self.springs.iter().map(|s| (s.a, s.b)).collect(),
            blocks,
            free: self.held.iter().map(Option::is_none).collect(),
        }
    }

    /// Advances `frames` frames with the chain at rest, then reports. A cancellation keeps the
    /// state reached.
    pub fn hang(
        &mut self,
        frames: u64,
        frame_s: f64,
        quota: Quota,
        cancel: impl Fn() -> bool,
    ) -> Result<Option<Stop>, Refusal> {
        if frames > quota.frames {
            return Err(Refusal::Quota("frames a run"));
        }
        let rest = self.rest_pose.clone();
        for k in 0..frames {
            if cancel() {
                return Ok(Some(Stop::Cancelled { frame: k }));
            }
            self.frame(&rest, frame_s, quota)?;
        }
        Ok(None)
    }
}

/// How deep `p` stands inside `c`, and the outward normal; `None` when outside.
fn depth(c: &Collider, p: V3) -> Option<(f64, V3)> {
    match *c {
        Collider::Floor { height } => (p[1] < height).then_some((height - p[1], [0., 1., 0.])),
        Collider::Sphere { center, radius } => {
            let d = sub(p, center);
            let r = norm(d);
            if r >= radius {
                None
            } else if r < 1e-12 {
                Some((radius, [0., 1., 0.]))
            } else {
                Some((radius - r, scale(d, 1. / r)))
            }
        }
    }
}

/// The validated tier's Hessian: per-node diagonal blocks and per-spring coupling blocks.
struct Hessian {
    diagonal: Vec<[[f64; 3]; 3]>,
    springs: Vec<(usize, usize)>,
    blocks: Vec<[[f64; 3]; 3]>,
    free: Vec<bool>,
}

fn mul(m: &[[f64; 3]; 3], v: V3) -> V3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}

impl Hessian {
    fn apply(&self, p: &[V3]) -> Vec<V3> {
        let mut out: Vec<V3> = p
            .iter()
            .enumerate()
            .map(|(n, &v)| {
                if self.free[n] {
                    mul(&self.diagonal[n], v)
                } else {
                    [0.; 3]
                }
            })
            .collect();
        for (&(a, b), k) in self.springs.iter().zip(&self.blocks) {
            if self.free[a] && self.free[b] {
                out[a] = sub(out[a], mul(k, p[b]));
                out[b] = sub(out[b], mul(k, p[a]));
            }
        }
        out
    }

    /// Solves H·d = −g over the free nodes by Jacobi-preconditioned conjugate gradients.
    fn solve(&self, free: &[usize], gradient: &[V3]) -> (Vec<V3>, u64) {
        let n = gradient.len();
        let mut d = vec![[0_f64; 3]; n];
        let mut r: Vec<V3> = (0..n)
            .map(|k| {
                if self.free[k] {
                    scale(gradient[k], -1.)
                } else {
                    [0.; 3]
                }
            })
            .collect();
        let precondition = |r: &[V3]| -> Vec<V3> {
            r.iter()
                .enumerate()
                .map(|(k, v)| {
                    let m = &self.diagonal[k];
                    [v[0] / m[0][0], v[1] / m[1][1], v[2] / m[2][2]]
                })
                .collect()
        };
        let inner = |a: &[V3], b: &[V3]| -> f64 { free.iter().map(|&k| dot(a[k], b[k])).sum() };
        let mut z = precondition(&r);
        let mut p = z.clone();
        let mut rz = inner(&r, &z);
        let target = 1e-24 * inner(&r, &r).max(1e-300);
        let limit = 4 * 3 * free.len().max(1);
        let mut iterations = 0_u64;
        for _ in 0..limit {
            if inner(&r, &r) <= target {
                break;
            }
            iterations = iterations.saturating_add(1);
            let q = self.apply(&p);
            let pq = inner(&p, &q);
            if pq <= 0. || !pq.is_finite() {
                break;
            }
            let alpha = rz / pq;
            for &k in free {
                d[k] = add(d[k], scale(p[k], alpha));
                r[k] = sub(r[k], scale(q[k], alpha));
            }
            z = precondition(&r);
            let next = inner(&r, &z);
            let beta = next / rz;
            rz = next;
            for &k in free {
                p[k] = add(z[k], scale(p[k], beta));
            }
        }
        (d, iterations)
    }
}

/// The bench's garment: a 0.32 m × 0.4 m knit panel of 5 × 11 nodes hung from the whole length of
/// the B41 mechanism's upper link (`crate::articulation::mechanism_chain`, along x at rest), 0.2
/// kg/m², 10 N/m warp and weft, damping 10 1/s.
pub fn panel(shear: f64) -> Garment {
    let columns = 5;
    Garment {
        name: "Knit panel".to_string(),
        columns,
        rows: 11,
        width: 0.32,
        height: 0.4,
        origin: [0., 0., 0.],
        material: Material {
            density: 0.2,
            warp: 10.,
            weft: 10.,
            shear,
            damping: 10.,
        },
        attachments: (0..columns)
            .map(|i| Attachment {
                node: i,
                link: 0,
                along: i as f64 / (columns - 1) as f64,
                offset: [0.; 3],
            })
            .collect(),
        colliders: Vec::new(),
    }
}

#[cfg(test)]
mod tests;
