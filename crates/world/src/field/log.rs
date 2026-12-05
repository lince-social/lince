//! A distance field's source: its edits in order, a cursor for undo and redo, and the log as
//! text (one edit per line, numbers in their shortest exact form, so a saved log reads back bit
//! for bit).

use std::borrow::Cow;
use std::fmt::Write as _;

use crate::math::Vec3;

/// What an edit does with its shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Material where the shape is.
    Add,
    /// No material where the shape is.
    Subtract,
    /// A protected opening: no material where the shape is, re-applied after every later edit,
    /// so no edit can close it.
    Protect,
}

impl Op {
    fn word(self) -> &'static str {
        match self {
            Op::Add => "add",
            Op::Subtract => "subtract",
            Op::Protect => "protect",
        }
    }

    fn read(word: &str) -> Option<Op> {
        Some(match word {
            "add" => Op::Add,
            "subtract" => Op::Subtract,
            "protect" => Op::Protect,
            _ => return None,
        })
    }
}

/// An analytic shape, in the field's coordinates (metres).
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Sphere {
        centre: Vec3,
        radius: f32,
    },
    /// An axis-aligned box by its centre and half sizes.
    Box {
        centre: Vec3,
        half: Vec3,
    },
    Capsule {
        a: Vec3,
        b: Vec3,
        radius: f32,
    },
    /// A round brush swept through a path: the capsules between its points (a sphere for one).
    Swept {
        path: Vec<Vec3>,
        radius: f32,
    },
}

/// Distance from `p` to the segment `a`–`b`.
#[inline]
pub fn segment_distance(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let l = ab.length_squared();
    let t = if l > 0.0 {
        ((p - a).dot(ab) / l).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p - (a + ab * t)).length()
}

fn overlaps(lo: Vec3, hi: Vec3, a_lo: Vec3, a_hi: Vec3) -> bool {
    lo.x <= a_hi.x
        && a_lo.x <= hi.x
        && lo.y <= a_hi.y
        && a_lo.y <= hi.y
        && lo.z <= a_hi.z
        && a_lo.z <= hi.z
}

impl Shape {
    /// Signed distance from `p`: negative inside.
    pub fn distance(&self, p: Vec3) -> f32 {
        match self {
            Shape::Sphere { centre, radius } => (p - *centre).length() - radius,
            Shape::Box { centre, half } => {
                let q = (p - *centre).abs() - *half;
                q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
            }
            Shape::Capsule { a, b, radius } => segment_distance(p, *a, *b) - radius,
            Shape::Swept { path, radius } => {
                let d = match path.as_slice() {
                    [] => f32::INFINITY,
                    [only] => (p - *only).length(),
                    _ => path
                        .windows(2)
                        .map(|w| segment_distance(p, w[0], w[1]))
                        .fold(f32::INFINITY, f32::min),
                };
                d - radius
            }
        }
    }

    /// Its bounds: lowest and highest corner.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        match self {
            Shape::Sphere { centre, radius } => (
                *centre - Vec3::splat(*radius),
                *centre + Vec3::splat(*radius),
            ),
            Shape::Box { centre, half } => (*centre - *half, *centre + *half),
            Shape::Capsule { a, b, radius } => (
                a.min(*b) - Vec3::splat(*radius),
                a.max(*b) + Vec3::splat(*radius),
            ),
            Shape::Swept { path, radius } => {
                let mut lo = Vec3::splat(f32::MAX);
                let mut hi = Vec3::splat(f32::MIN);
                for p in path {
                    lo = lo.min(*p);
                    hi = hi.max(*p);
                }
                (lo - Vec3::splat(*radius), hi + Vec3::splat(*radius))
            }
        }
    }

    /// The part of the shape that matters inside the box `lo`–`hi` (already grown by the band):
    /// `None` when its bounds miss the box; a swept brush keeps only its segments near the box.
    /// Exact: a part left out is farther than the band from every point of the box.
    pub fn near(&self, lo: Vec3, hi: Vec3) -> Option<Cow<'_, Shape>> {
        let (a, b) = self.bounds();
        if !overlaps(lo, hi, a, b) {
            return None;
        }
        let Shape::Swept { path, radius } = self else {
            return Some(Cow::Borrowed(self));
        };
        if path.len() < 3 {
            return Some(Cow::Borrowed(self));
        }
        let r = Vec3::splat(*radius);
        let mut kept: Vec<Vec3> = Vec::new();
        let mut pieces: Vec<Shape> = Vec::new();
        for w in path.windows(2) {
            let (s_lo, s_hi) = (w[0].min(w[1]) - r, w[0].max(w[1]) + r);
            if !overlaps(lo, hi, s_lo, s_hi) {
                if kept.len() > 1 {
                    pieces.push(Shape::Swept {
                        path: std::mem::take(&mut kept),
                        radius: *radius,
                    });
                }
                kept.clear();
                continue;
            }
            if kept.last() != Some(&w[0]) {
                kept.clear();
                kept.push(w[0]);
            }
            kept.push(w[1]);
        }
        if kept.len() > 1 {
            pieces.push(Shape::Swept {
                path: kept,
                radius: *radius,
            });
        }
        match pieces.len() {
            0 => None,
            1 => pieces.pop().map(Cow::Owned),
            // Separate runs of the path near the box: the whole brush (exact, rarely slower).
            _ => Some(Cow::Borrowed(self)),
        }
    }
}

/// One edit of the log.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub op: Op,
    pub shape: Shape,
}

/// The edits in order and how many of them are applied: those after the cursor can be redone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Log {
    edits: Vec<Edit>,
    applied: usize,
}

/// The first line of a saved log.
pub const HEADER: &str = "lince-field-log 1";

impl Log {
    /// A log of `edits`, the first `applied` of them applied.
    pub fn new(edits: Vec<Edit>, applied: usize) -> Log {
        let applied = applied.min(edits.len());
        Log { edits, applied }
    }

    /// The applied edits, in order.
    pub fn applied(&self) -> &[Edit] {
        &self.edits[..self.applied]
    }

    /// Every edit, the undone ones too.
    pub fn edits(&self) -> &[Edit] {
        &self.edits
    }

    pub fn can_undo(&self) -> bool {
        self.applied > 0
    }

    pub fn can_redo(&self) -> bool {
        self.applied < self.edits.len()
    }

    /// Appends `edit` as applied, dropping what could be redone.
    pub fn push(&mut self, edit: Edit) {
        self.edits.truncate(self.applied);
        self.edits.push(edit);
        self.applied = self.edits.len();
    }

    /// Moves the cursor back over the last applied edit, which it gives.
    pub fn undo(&mut self) -> Option<&Edit> {
        if self.applied == 0 {
            return None;
        }
        self.applied -= 1;
        self.edits.get(self.applied)
    }

    /// Moves the cursor forward over the next undone edit, which it gives.
    pub fn redo(&mut self) -> Option<&Edit> {
        let e = self.edits.get(self.applied)?;
        self.applied += 1;
        Some(e)
    }

    /// The log as text: the header, `sample S`, `applied N`, then one edit per line.
    pub fn encode(&self, sample: f32) -> String {
        let mut out = format!("{HEADER}\nsample {sample}\napplied {}\n", self.applied);
        let v = |out: &mut String, p: Vec3| {
            let _ = write!(out, " {} {} {}", p.x, p.y, p.z);
        };
        for e in &self.edits {
            out.push_str(e.op.word());
            match &e.shape {
                Shape::Sphere { centre, radius } => {
                    out.push_str(" sphere");
                    v(&mut out, *centre);
                    let _ = write!(out, " {radius}");
                }
                Shape::Box { centre, half } => {
                    out.push_str(" box");
                    v(&mut out, *centre);
                    v(&mut out, *half);
                }
                Shape::Capsule { a, b, radius } => {
                    out.push_str(" capsule");
                    v(&mut out, *a);
                    v(&mut out, *b);
                    let _ = write!(out, " {radius}");
                }
                Shape::Swept { path, radius } => {
                    let _ = write!(out, " swept {radius} {}", path.len());
                    for p in path {
                        v(&mut out, *p);
                    }
                }
            }
            out.push('\n');
        }
        out
    }

    /// A log read back from [`Log::encode`]'s text, with its sample size.
    pub fn decode(text: &str) -> Result<(Log, f32), String> {
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        if lines.next().map(str::trim) != Some(HEADER) {
            return Err("not a field log".into());
        }
        let number = |line: Option<&str>, word: &str| -> Result<String, String> {
            line.and_then(|l| l.trim().strip_prefix(word))
                .map(|r| r.trim().to_string())
                .ok_or_else(|| format!("the log has no {word}"))
        };
        let sample: f32 = number(lines.next(), "sample")?
            .parse()
            .map_err(|_| "the sample size does not read".to_string())?;
        if !(sample.is_finite() && sample > 0.0) {
            return Err("the sample size is not positive".into());
        }
        let applied: usize = number(lines.next(), "applied")?
            .parse()
            .map_err(|_| "the cursor does not read".to_string())?;
        let mut edits = Vec::new();
        for (n, line) in lines.enumerate() {
            edits.push(read_edit(line).ok_or_else(|| format!("edit {} does not read", n + 1))?);
        }
        if applied > edits.len() {
            return Err("the cursor is past the last edit".into());
        }
        Ok((Log { edits, applied }, sample))
    }
}

fn read_edit(line: &str) -> Option<Edit> {
    let mut w = line.split_whitespace();
    let op = Op::read(w.next()?)?;
    let kind = w.next()?;
    let nums: Vec<f32> = w.map(|s| s.parse::<f32>()).collect::<Result<_, _>>().ok()?;
    if nums.iter().any(|n| !n.is_finite()) {
        return None;
    }
    let v = |i: usize| Vec3::new(nums[i], nums[i + 1], nums[i + 2]);
    let shape = match (kind, nums.len()) {
        ("sphere", 4) => Shape::Sphere {
            centre: v(0),
            radius: nums[3],
        },
        ("box", 6) => Shape::Box {
            centre: v(0),
            half: v(3),
        },
        ("capsule", 7) => Shape::Capsule {
            a: v(0),
            b: v(3),
            radius: nums[6],
        },
        ("swept", n) if n >= 2 => {
            let count = nums[1] as usize;
            if n != 2 + 3 * count || count == 0 {
                return None;
            }
            Shape::Swept {
                path: (0..count).map(|i| v(2 + 3 * i)).collect(),
                radius: nums[0],
            }
        }
        _ => return None,
    };
    Some(Edit { op, shape })
}
