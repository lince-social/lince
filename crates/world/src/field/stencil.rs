//! Typed fields and the one stencil kernel (M7.R4, FLD.T03).
//!
//! A typed brick holds a scalar or a vector with its unit: one plane of 8³ `f32` per component,
//! twice — the samples a step reads and the samples it writes, swapped after the step. The kernel
//! walks rows of 8 samples along x, so a rule sees its centre and six neighbours as eight lanes
//! each (`[f32; 8]`) and the compiler turns its lane loops into SIMD on the CPU; no GPU and no new
//! crate. Neighbours across a brick's face come from the neighbouring brick, or the field's
//! background where none is held (a fixed boundary). Cellular automata, diffusion and
//! finite-volume heat are rules of this one kernel.
//!
//! A rule may also read the four diagonal rows of the x–y plane (a Moore neighbourhood in a
//! plane, [`Rule::DIAGONALS`]), gathered across the bricks at a brick's edges, and may live in the
//! plane z = 0 of each brick alone ([`Rule::PLANAR`]: a two-dimensional field such as a cellular
//! automaton's, stage 046a), where the kernel walks only that plane's rows.

use super::{BrickKey, Frame, KeyMap, SAMPLES, SIDE};

/// A row of eight samples along x.
pub type Row = [f32; SIDE];

/// The centre row and its six neighbours: −x, +x, −y, +y, −z, +z; and, for a rule that reads
/// them ([`Rule::DIAGONALS`]), the four diagonal rows of the x–y plane: (−x −y), (+x −y),
/// (−x +y), (+x +y). A rule that does not read them gets the background there.
#[derive(Clone, Copy, Debug)]
pub struct Rows<'a> {
    pub centre: &'a Row,
    pub around: [&'a Row; 6],
    pub diagonals: [&'a Row; 4],
}

/// A rule the kernel steps: from the rows around, the centre row's next values.
pub trait Rule {
    /// Whether the rule reads the diagonal rows of the x–y plane ([`Rows::diagonals`]); the
    /// kernel gathers them only then.
    const DIAGONALS: bool = false;
    /// Whether the rule lives in the plane z = 0 of each brick (a two-dimensional field): the
    /// kernel steps only that plane's rows, and the other planes keep what they hold.
    const PLANAR: bool = false;
    fn row(&self, rows: Rows<'_>, out: &mut Row);
}

/// Diffusion, and heat by finite volumes on cubic cells: `u + rate · Σ (neighbour − u)`, with
/// `rate = α · Δt / h²` (stable up to 1/6).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Diffusion {
    pub rate: f32,
}

impl Rule for Diffusion {
    fn row(&self, rows: Rows<'_>, out: &mut Row) {
        let [xm, xp, ym, yp, zm, zp] = rows.around;
        for (l, o) in out.iter_mut().enumerate() {
            let c = rows.centre[l];
            let sum = xm[l] + xp[l] + ym[l] + yp[l] + zm[l] + zp[l];
            *o = c + self.rate * (sum - 6.0 * c);
        }
    }
}

/// A cellular automaton over the six face neighbours: a live cell (value above ½) stays alive
/// with `survive.0 ..= survive.1` live neighbours; a dead one comes alive with `birth.0 ..=
/// birth.1`. Values are 0 or 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Automaton {
    pub birth: (f32, f32),
    pub survive: (f32, f32),
}

impl Rule for Automaton {
    fn row(&self, rows: Rows<'_>, out: &mut Row) {
        let [xm, xp, ym, yp, zm, zp] = rows.around;
        let live = |v: f32| if v > 0.5 { 1.0 } else { 0.0 };
        for (l, o) in out.iter_mut().enumerate() {
            let n =
                live(xm[l]) + live(xp[l]) + live(ym[l]) + live(yp[l]) + live(zm[l]) + live(zp[l]);
            let (lo, hi) = if rows.centre[l] > 0.5 {
                self.survive
            } else {
                self.birth
            };
            *o = if (lo..=hi).contains(&n) { 1.0 } else { 0.0 };
        }
    }
}

/// A typed brick: its planes now and the planes a step writes.
#[derive(Clone, Debug, PartialEq)]
pub struct TypedBrick {
    front: Box<[[f32; SAMPLES]]>,
    back: Box<[[f32; SAMPLES]]>,
}

/// A sparse field of scalars or vectors with a unit.
#[derive(Clone, Debug)]
pub struct TypedField {
    pub frame: Frame,
    /// Metres between samples.
    pub sample: f32,
    /// The samples' unit (`"K"`, `"m/s"`, `"1"`).
    pub unit: String,
    /// 1 for a scalar, 3 for a vector.
    components: usize,
    /// The value where no brick is held, and the fixed boundary the kernel reads there.
    pub background: f32,
    bricks: KeyMap<TypedBrick>,
}

impl TypedField {
    /// An empty field of `components` per sample (1: a scalar; 3: a vector).
    pub fn new(
        frame: Frame,
        sample: f32,
        unit: &str,
        components: usize,
        background: f32,
    ) -> TypedField {
        TypedField {
            frame,
            sample,
            unit: unit.to_string(),
            components: components.max(1),
            background,
            bricks: KeyMap::default(),
        }
    }

    pub fn components(&self) -> usize {
        self.components
    }

    /// The bricks held.
    pub fn len(&self) -> usize {
        self.bricks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bricks.is_empty()
    }

    /// Holds brick `key`, filled with the background, if it is not held yet.
    pub fn activate(&mut self, key: BrickKey) {
        let (n, bg) = (self.components, self.background);
        self.bricks.entry(key).or_insert_with(|| TypedBrick {
            front: vec![[bg; SAMPLES]; n].into_boxed_slice(),
            back: vec![[bg; SAMPLES]; n].into_boxed_slice(),
        });
    }

    /// Component `c` of global sample `s` (the background where no brick is held).
    pub fn get(&self, s: [i32; 3], c: usize) -> f32 {
        let (key, at) = BrickKey::of_sample(s);
        self.bricks
            .get(&key)
            .and_then(|b| b.front.get(c))
            .map_or(self.background, |p| p[at])
    }

    /// Sets component `c` of global sample `s`, holding its brick.
    pub fn set(&mut self, s: [i32; 3], c: usize, v: f32) {
        let (key, at) = BrickKey::of_sample(s);
        self.activate(key);
        if let Some(p) = self.bricks.get_mut(&key).and_then(|b| b.front.get_mut(c)) {
            p[at] = v;
        }
    }

    /// The sum of component `c` over every held sample.
    pub fn total(&self, c: usize) -> f64 {
        self.bricks
            .values()
            .filter_map(|b| b.front.get(c))
            .map(|p| p.iter().map(|&v| f64::from(v)).sum::<f64>())
            .sum()
    }

    /// Component `c` of brick `key`'s samples now, x fastest ([`super::index`]); `None` where no
    /// brick is held.
    pub fn brick(&self, key: BrickKey, c: usize) -> Option<&[f32; SAMPLES]> {
        self.bricks.get(&key).and_then(|b| b.front.get(c))
    }

    /// Whether the last [`TypedField::step`] changed any sample: the samples now against the
    /// samples it read. Meaningful right after a step, before any [`TypedField::set`].
    pub fn changed(&self) -> bool {
        self.bricks.values().any(|b| b.front != b.back)
    }

    /// One step of `rule` over every held brick and component: each brick reads the samples now
    /// (its own and its neighbours') and writes its second buffer; then the buffers swap.
    pub fn step<R: Rule>(&mut self, rule: &R) {
        let mut writes: Vec<(BrickKey, Box<[[f32; SAMPLES]]>)> = self
            .bricks
            .iter_mut()
            .map(|(k, b)| (*k, std::mem::take(&mut b.back)))
            .collect();
        let background: Row = [self.background; SIDE];
        for (key, back) in writes.iter_mut() {
            let key = *key;
            let Some(brick) = self.bricks.get(&key) else {
                continue;
            };
            let near = |d: [i32; 3]| self.bricks.get(&key.offset(d));
            let faces = [
                near([-1, 0, 0]),
                near([1, 0, 0]),
                near([0, -1, 0]),
                near([0, 1, 0]),
                near([0, 0, -1]),
                near([0, 0, 1]),
            ];
            // The bricks across the edges of the x–y plane, for the diagonal rows.
            let edges = if R::DIAGONALS {
                [
                    near([-1, -1, 0]),
                    near([1, -1, 0]),
                    near([-1, 1, 0]),
                    near([1, 1, 0]),
                ]
            } else {
                [None; 4]
            };
            for (c, out) in back.iter_mut().enumerate() {
                let plane: &[Row] = brick.front[c].as_chunks::<SIDE>().0;
                let rows: [Option<&[Row]>; 6] =
                    faces.map(|f| f.map(|b| b.front[c].as_chunks::<SIDE>().0));
                let corners: [Option<&[Row]>; 4] =
                    edges.map(|f| f.map(|b| b.front[c].as_chunks::<SIDE>().0));
                let outs: &mut [Row] = out.as_chunks_mut::<SIDE>().0;
                step_plane(rule, plane, &rows, &corners, &background, outs);
            }
        }
        for (key, back) in writes {
            if let Some(b) = self.bricks.get_mut(&key) {
                b.back = back;
                std::mem::swap(&mut b.front, &mut b.back);
            }
        }
    }
}

/// The kernel over one plane of one brick: `plane` its rows now, `faces` the rows of the six
/// neighbouring bricks' same plane (−x, +x, −y, +y, −z, +z), `edges` those of the four bricks
/// across the x–y edges ((−x −y), (+x −y), (−x +y), (+x +y); read only for a rule's diagonals),
/// `outs` the rows it writes.
fn step_plane<R: Rule>(
    rule: &R,
    plane: &[Row],
    faces: &[Option<&[Row]>; 6],
    edges: &[Option<&[Row]>; 4],
    background: &Row,
    outs: &mut [Row],
) {
    let lane = |f: usize, row: usize, l: usize| faces[f].map_or(background[l], |p| p[row][l]);
    let edge = |e: usize, row: usize, l: usize| edges[e].map_or(background[l], |p| p[row][l]);
    let depth = if R::PLANAR {
        // The planes above z = 0 keep what they hold.
        outs[SIDE..].copy_from_slice(&plane[SIDE..]);
        1
    } else {
        SIDE
    };
    for k in 0..depth {
        for j in 0..SIDE {
            let r = j + SIDE * k;
            let centre = &plane[r];
            let mut xm = [0f32; SIDE];
            let mut xp = [0f32; SIDE];
            xm[0] = lane(0, r, SIDE - 1);
            xm[1..].copy_from_slice(&centre[..SIDE - 1]);
            xp[..SIDE - 1].copy_from_slice(&centre[1..]);
            xp[SIDE - 1] = lane(1, r, 0);
            let ym = neighbour(
                plane,
                faces[2],
                background,
                j.checked_sub(1).map(|jj| jj + SIDE * k),
                (SIDE - 1) + SIDE * k,
            );
            let yp = neighbour(
                plane,
                faces[3],
                background,
                (j + 1 < SIDE).then_some(r + 1),
                SIDE * k,
            );
            let zm = neighbour(
                plane,
                faces[4],
                background,
                k.checked_sub(1).map(|kk| j + SIDE * kk),
                j + SIDE * (SIDE - 1),
            );
            let zp = neighbour(
                plane,
                faces[5],
                background,
                (k + 1 < SIDE).then_some(r + SIDE),
                j,
            );
            let mut diagonals = [*background; 4];
            if R::DIAGONALS {
                // The samples just beyond x = −1 and x = 8 on the rows below (y − 1) and above
                // (y + 1): in the brick across the x face, or across an x–y edge.
                let below = j.checked_sub(1).map(|jj| jj + SIDE * k);
                let above = (j + 1 < SIDE).then_some(r + 1);
                let edge_below = (SIDE - 1) + SIDE * k;
                let edge_above = SIDE * k;
                let [below_left, below_right] = match below {
                    Some(row) => [lane(0, row, SIDE - 1), lane(1, row, 0)],
                    None => [edge(0, edge_below, SIDE - 1), edge(1, edge_below, 0)],
                };
                let [above_left, above_right] = match above {
                    Some(row) => [lane(0, row, SIDE - 1), lane(1, row, 0)],
                    None => [edge(2, edge_above, SIDE - 1), edge(3, edge_above, 0)],
                };
                let [dl, dr, ul, ur] = &mut diagonals;
                dl[0] = below_left;
                dl[1..].copy_from_slice(&ym[..SIDE - 1]);
                dr[..SIDE - 1].copy_from_slice(&ym[1..]);
                dr[SIDE - 1] = below_right;
                ul[0] = above_left;
                ul[1..].copy_from_slice(&yp[..SIDE - 1]);
                ur[..SIDE - 1].copy_from_slice(&yp[1..]);
                ur[SIDE - 1] = above_right;
            }
            let [dl, dr, ul, ur] = &diagonals;
            rule.row(
                Rows {
                    centre,
                    around: [&xm, &xp, ym, yp, zm, zp],
                    diagonals: [dl, dr, ul, ur],
                },
                &mut outs[r],
            );
        }
    }
}

/// A neighbouring row: row `inside` of the brick's own plane, else row `other` of the brick
/// across the face, else the background.
fn neighbour<'a>(
    plane: &'a [Row],
    face: Option<&'a [Row]>,
    background: &'a Row,
    inside: Option<usize>,
    other: usize,
) -> &'a Row {
    match inside {
        Some(row) => &plane[row],
        None => face.map_or(background, |p| &p[other]),
    }
}
