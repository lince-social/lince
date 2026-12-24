use super::{BrickKey, Frame, KeyMap, SAMPLES, SIDE};

pub type Row = [f32; SIDE];

#[derive(Clone, Copy, Debug)]
pub struct Rows<'a> {
    pub centre: &'a Row,
    pub around: [&'a Row; 6],
    pub diagonals: [&'a Row; 4],
}

pub trait Rule {
    const DIAGONALS: bool = false;
    const PLANAR: bool = false;
    fn row(&self, rows: Rows<'_>, out: &mut Row);
}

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

#[derive(Clone, Debug, PartialEq)]
pub struct TypedBrick {
    front: Box<[[f32; SAMPLES]]>,
    back: Box<[[f32; SAMPLES]]>,
}

#[derive(Clone, Debug)]
pub struct TypedField {
    pub frame: Frame,
    pub sample: f32,
    pub unit: String,
    components: usize,
    pub background: f32,
    bricks: KeyMap<TypedBrick>,
}

impl TypedField {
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

    pub fn len(&self) -> usize {
        self.bricks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bricks.is_empty()
    }

    pub fn activate(&mut self, key: BrickKey) {
        let (n, bg) = (self.components, self.background);
        self.bricks.entry(key).or_insert_with(|| TypedBrick {
            front: vec![[bg; SAMPLES]; n].into_boxed_slice(),
            back: vec![[bg; SAMPLES]; n].into_boxed_slice(),
        });
    }

    pub fn get(&self, s: [i32; 3], c: usize) -> f32 {
        let (key, at) = BrickKey::of_sample(s);
        self.bricks
            .get(&key)
            .and_then(|b| b.front.get(c))
            .map_or(self.background, |p| p[at])
    }

    pub fn set(&mut self, s: [i32; 3], c: usize, v: f32) {
        let (key, at) = BrickKey::of_sample(s);
        self.activate(key);
        if let Some(p) = self.bricks.get_mut(&key).and_then(|b| b.front.get_mut(c)) {
            p[at] = v;
        }
    }

    pub fn total(&self, c: usize) -> f64 {
        self.bricks
            .values()
            .filter_map(|b| b.front.get(c))
            .map(|p| p.iter().map(|&v| f64::from(v)).sum::<f64>())
            .sum()
    }

    pub fn brick(&self, key: BrickKey, c: usize) -> Option<&[f32; SAMPLES]> {
        self.bricks.get(&key).and_then(|b| b.front.get(c))
    }

    pub fn changed(&self) -> bool {
        self.bricks.values().any(|b| b.front != b.back)
    }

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
