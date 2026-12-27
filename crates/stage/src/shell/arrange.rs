use crate::geom::DRect;
use lince_wire::{Arrangement, NO_GROUP, cards::groups};

const GOLDEN: f64 = 2.399_963_229_728_653;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub order: u32,
    pub group: [u32; 2],
    pub size: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub centre: [f32; 2],
    pub size: [f32; 2],
}

pub fn arrange(arrangement: &Arrangement, cards: &[Card]) -> Vec<Option<Slot>> {
    match arrangement {
        Arrangement::Container(_) | Arrangement::Plane { .. } => vec![None; cards.len()],
        Arrangement::Grid {
            columns,
            card_width,
            gap,
            inset,
            min_height,
            max_height,
        } => {
            let mut idx: Vec<usize> = (0..cards.len()).collect();
            idx.sort_by_key(|&i| (cards[i].order, i));
            let slots = grid(
                cards,
                &idx,
                (*columns).max(1) as usize,
                *card_width,
                *gap,
                [*inset, *inset],
                *min_height,
                *max_height,
            );
            let mut out = vec![None; cards.len()];
            for (k, s) in slots.into_iter().enumerate() {
                out[idx[k]] = s;
            }
            out
        }
        Arrangement::Groups {
            columns,
            card_width,
            gap,
            inset,
            x,
            y,
            x_rightward,
            y_downward,
        } => {
            let mut out = vec![None; cards.len()];
            let cols = (*columns).max(1) as usize;
            let nx = x.len().max(1);
            let ny = y.len().max(1);
            let band_w = cols as f32 * card_width + (cols as f32 - 1.0) * gap;
            let mut top = inset + groups::COLUMN_TITLES;
            for by in 0..ny {
                let gy = if *y_downward { by } else { ny - 1 - by };
                let mut band_h: f32 = 0.0;
                for bx in 0..nx {
                    let gx = if *x_rightward { bx } else { nx - 1 - bx };
                    let mut idx: Vec<usize> = (0..cards.len())
                        .filter(|&i| {
                            group_of(cards[i].group[0], x.len()) == gx
                                && group_of(cards[i].group[1], y.len()) == gy
                        })
                        .collect();
                    idx.sort_by_key(|&i| (cards[i].order, i));
                    let left = inset + groups::ROW_TITLES + bx as f32 * (band_w + groups::BAND_GAP);
                    let slots = grid(
                        cards,
                        &idx,
                        cols,
                        *card_width,
                        *gap,
                        [left, top],
                        0.0,
                        f32::INFINITY,
                    );
                    for (k, s) in slots.into_iter().enumerate() {
                        if let Some(s) = s {
                            band_h = band_h.max(s.centre[1] + s.size[1] * 0.5 - top);
                            out[idx[k]] = Some(s);
                        }
                    }
                }
                top += band_h + groups::BAND_GAP;
            }
            out
        }
        Arrangement::Graph(_) | Arrangement::Anchored(_) => vec![None; cards.len()],
    }
}

pub fn graph_seeds(centre: [f64; 2], sizes: &[[f32; 2]], clearance: f64) -> Vec<[f64; 2]> {
    const SPREAD: f64 = 3.0;
    let n = sizes.len().max(1) as f64;
    let area: f64 = sizes
        .iter()
        .map(|s| (s[0] as f64 + clearance) * (s[1] as f64 + clearance))
        .sum::<f64>()
        / n;
    let c = (SPREAD * area / std::f64::consts::PI).sqrt();
    (0..sizes.len())
        .map(|k| {
            let r = c * (k as f64 + 0.5).sqrt();
            let a = k as f64 * GOLDEN;
            [centre[0] + r * a.cos(), centre[1] + r * a.sin()]
        })
        .collect()
}

fn group_of(g: u32, n: usize) -> usize {
    if g == NO_GROUP || g as usize >= n.max(1) {
        0
    } else {
        g as usize
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "the grid's parameters, as the arrangement names them"
)]
fn grid(
    cards: &[Card],
    idx: &[usize],
    cols: usize,
    card_w: f32,
    gap: f32,
    origin: [f32; 2],
    min_h: f32,
    max_h: f32,
) -> Vec<Option<Slot>> {
    let mut out = Vec::with_capacity(idx.len());
    let mut y = origin[1];
    for line in idx.chunks(cols) {
        let h = line
            .iter()
            .map(|&i| cards[i].size[1])
            .fold(0.0f32, f32::max)
            .clamp(min_h, max_h.max(min_h));
        for (c, &i) in line.iter().enumerate() {
            let x = origin[0] + c as f32 * (card_w + gap);
            let ch = cards[i].size[1].clamp(min_h, h);
            out.push(Some(Slot {
                centre: [x + card_w * 0.5, y + ch * 0.5],
                size: [card_w, ch],
            }));
        }
        y += h + gap;
    }
    out
}

#[derive(Default)]
struct Skyline(Vec<DRect>);

impl Skyline {
    fn nearest(&self, [w, h]: [f64; 2], angle: f64) -> [f64; 2] {
        let (sin, cos) = angle.sin_cos();
        let mut best = (f64::INFINITY, 0.0);
        let mut place = [0.0, 0.0];
        let contacts = self.0.iter().flat_map(|s| [s.x0 - w, s.x1 + w]);
        for x in std::iter::once(0.0).chain(contacts) {
            if x * x > best.0 {
                continue;
            }
            let first = self.0.partition_point(|s| s.x1 <= x - w);
            let (mut top, mut bottom) = (f64::INFINITY, f64::NEG_INFINITY);
            for s in &self.0[first..] {
                if s.x0 >= x + w {
                    break;
                }
                top = top.min(s.y0);
                bottom = bottom.max(s.y1);
            }
            for y in [(top - h).min(0.0), (bottom + h).max(0.0)] {
                let score = (x * x + y * y, -(x * cos + y * sin));
                if score < best {
                    best = score;
                    place = [x, y];
                }
            }
        }
        place
    }

    fn add(&mut self, rect: DRect) {
        let spans = &mut self.0;
        let Some(first) = spans.first().copied() else {
            spans.push(rect);
            return;
        };
        if rect.x0 < first.x0 {
            spans.insert(
                0,
                DRect {
                    x1: first.x0,
                    ..rect
                },
            );
        }
        let right = spans.last().unwrap().x1;
        if rect.x1 > right {
            spans.push(DRect { x0: right, ..rect });
        }
        for x in [rect.x0, rect.x1] {
            let i = spans.partition_point(|s| s.x1 <= x);
            if let Some(s) = spans.get(i).copied()
                && s.x0 < x
            {
                spans[i].x1 = x;
                spans.insert(i + 1, DRect { x0: x, ..s });
            }
        }
        let first = spans.partition_point(|s| s.x1 <= rect.x0);
        for s in &mut spans[first..] {
            if s.x0 >= rect.x1 {
                break;
            }
            s.y0 = s.y0.min(rect.y0);
            s.y1 = s.y1.max(rect.y1);
        }
        spans.dedup_by(|b, a| {
            if a.y0 != b.y0 || a.y1 != b.y1 {
                return false;
            }
            a.x1 = b.x1;
            true
        });
    }
}

pub fn gather_offsets(sizes: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut order: Vec<_> = (0..sizes.len()).collect();
    let area = |i: usize| sizes[i][0] * sizes[i][1];
    order.sort_by(|&a, &b| area(b).total_cmp(&area(a)));
    let mut skyline = Skyline::default();
    let mut pos = vec![[0.0, 0.0]; sizes.len()];
    let mut bounds = DRect::default();
    for i in order {
        let half = sizes[i].map(|v| (v + 24.0) * 0.5);
        let [x, y] = skyline.nearest(half, i as f64 * GOLDEN);
        pos[i] = [x, y];
        let rect = DRect {
            x0: x - half[0],
            y0: y - half[1],
            x1: x + half[0],
            y1: y + half[1],
        };
        skyline.add(rect);
        bounds.x0 = bounds.x0.min(rect.x0);
        bounds.x1 = bounds.x1.max(rect.x1);
        bounds.y0 = bounds.y0.min(rect.y0);
        bounds.y1 = bounds.y1.max(rect.y1);
    }
    for p in &mut pos {
        p[0] -= (bounds.x0 + bounds.x1) * 0.5;
        p[1] -= (bounds.y0 + bounds.y1) * 0.5;
    }
    pos
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchoredCard {
    pub at: [f32; 2],
    pub size: [f32; 2],
    pub side: Option<[f32; 2]>,
    pub carried: Option<[f32; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchoredRule {
    pub centre: [f32; 2],
    pub radius: f32,
    pub clearance: f32,
    pub reach: f32,
    pub gap: f32,
}

pub fn anchored(rule: &AnchoredRule, cards: &[AnchoredCard]) -> Vec<[f32; 2]> {
    let norm = |v: [f32; 2]| {
        let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
        (l > 1e-6).then(|| [v[0] / l, v[1] / l])
    };
    let clear = rule.radius + rule.clearance;
    let off_disc = |mut c: [f32; 2], h: [f32; 2]| {
        for _ in 0..8 {
            let d = [c[0] - rule.centre[0], c[1] - rule.centre[1]];
            let near = [
                d[0] - d[0].clamp(-h[0], h[0]),
                d[1] - d[1].clamp(-h[1], h[1]),
            ];
            let dist = (near[0] * near[0] + near[1] * near[1]).sqrt();
            if dist >= clear {
                break;
            }
            let out = norm(d).unwrap_or([0.0, 1.0]);
            let step = clear - dist + 0.01;
            c = [c[0] + out[0] * step, c[1] + out[1] * step];
        }
        c
    };
    let on_disc = |c: [f32; 2], h: [f32; 2]| {
        let d = [c[0] - rule.centre[0], c[1] - rule.centre[1]];
        let near = [
            d[0] - d[0].clamp(-h[0], h[0]),
            d[1] - d[1].clamp(-h[1], h[1]),
        ];
        (near[0] * near[0] + near[1] * near[1]).sqrt() < clear - 0.02
    };
    let mut placed: Vec<([f32; 2], [f32; 2])> = Vec::with_capacity(cards.len());
    let step_off = |placed: &[([f32; 2], [f32; 2])], c: [f32; 2], h: [f32; 2]| {
        placed.iter().find_map(|&(pc, ph)| {
            let d = [c[0] - pc[0], c[1] - pc[1]];
            let over = [
                h[0] + ph[0] + rule.gap - d[0].abs(),
                h[1] + ph[1] + rule.gap - d[1].abs(),
            ];
            (over[0] > 0.0 && over[1] > 0.0).then(|| {
                let k = usize::from(over[1] < over[0]);
                let mut push = [0.0, 0.0];
                push[k] = (over[k] + 0.1) * if d[k] < 0.0 { -1.0 } else { 1.0 };
                push
            })
        })
    };
    for card in cards {
        let h = [card.size[0] * 0.5, card.size[1] * 0.5];
        let side = card
            .side
            .and_then(norm)
            .or_else(|| norm([card.at[0] - rule.centre[0], card.at[1] - rule.centre[1]]))
            .unwrap_or([0.0, 1.0]);
        let along = h[0] * side[0].abs() + h[1] * side[1].abs() + rule.reach;
        let rest = card
            .carried
            .unwrap_or([card.at[0] + side[0] * along, card.at[1] + side[1] * along]);
        let mut c = off_disc(rest, h);
        let mut free = false;
        for _ in 0..32 {
            match step_off(&placed, c, h) {
                Some(push) => c = off_disc([c[0] + push[0], c[1] + push[1]], h),
                None => {
                    free = true;
                    break;
                }
            }
        }
        if !free {
            let from = c;
            let stride = (card.size[1] + rule.gap).max(32.0);
            for k in 1..4096u32 {
                let (a, r) = (k as f32 * 2.399_963_1, (k as f32).sqrt() * stride);
                let p = [from[0] + a.cos() * r, from[1] + a.sin() * r];
                if !on_disc(p, h) && step_off(&placed, p, h).is_none() {
                    c = p;
                    break;
                }
            }
        }
        placed.push((c, h));
    }
    placed.into_iter().map(|(c, _)| c).collect()
}

#[cfg(test)]
mod anchored_tests {
    use super::*;

    const RULE: AnchoredRule = AnchoredRule {
        centre: [200.0, 200.0],
        radius: 150.0,
        clearance: 18.0,
        reach: 30.0,
        gap: 8.0,
    };

    fn apart(a: ([f32; 2], [f32; 2]), b: ([f32; 2], [f32; 2]), gap: f32) -> bool {
        (a.0[0] - b.0[0]).abs() >= (a.1[0] + b.1[0]) * 0.5 + gap - 0.01
            || (a.0[1] - b.0[1]).abs() >= (a.1[1] + b.1[1]) * 0.5 + gap - 0.01
    }

    fn from_disc(c: [f32; 2], size: [f32; 2]) -> f32 {
        let d = [c[0] - RULE.centre[0], c[1] - RULE.centre[1]];
        let near = [
            d[0] - d[0].clamp(-size[0] * 0.5, size[0] * 0.5),
            d[1] - d[1].clamp(-size[1] * 0.5, size[1] * 0.5),
        ];
        (near[0] * near[0] + near[1] * near[1]).sqrt()
    }

    #[test]
    fn a_card_rests_outside_the_face_on_the_side_of_its_point() {
        let card = AnchoredCard {
            at: [350.0, 200.0],
            size: [200.0, 60.0],
            side: None,
            carried: None,
        };
        assert_eq!(
            anchored(&RULE, &[card]),
            vec![[350.0 + 100.0 + 30.0, 200.0]]
        );
        let inner = AnchoredCard {
            at: [230.0, 200.0],
            size: [200.0, 60.0],
            side: None,
            carried: None,
        };
        let c = anchored(&RULE, &[inner])[0];
        assert!(
            (from_disc(c, inner.size) - 168.0).abs() < 0.05 && c[1] == 200.0,
            "{c:?}"
        );
        let under = AnchoredCard {
            at: [200.0, 420.0],
            size: [200.0, 60.0],
            side: None,
            carried: None,
        };
        assert_eq!(
            anchored(&RULE, &[under]),
            vec![[200.0, 420.0 + 30.0 + 30.0]]
        );
        let beside = AnchoredCard {
            side: Some([2.0, 0.0]),
            ..under
        };
        assert_eq!(
            anchored(&RULE, &[beside]),
            vec![[200.0 + 100.0 + 30.0, 420.0]]
        );
        let middle = AnchoredCard {
            at: [200.0, 200.0],
            size: [100.0, 40.0],
            side: None,
            carried: None,
        };
        assert!(anchored(&RULE, &[middle])[0][1] > 200.0 + 150.0);
    }

    #[test]
    fn cards_never_overlap_and_the_same_points_give_the_same_places() {
        let card = AnchoredCard {
            at: [350.0, 200.0],
            size: [200.0, 60.0],
            side: None,
            carried: None,
        };
        let two = anchored(&RULE, &[card, card]);
        assert!(
            apart((two[0], card.size), (two[1], card.size), RULE.gap),
            "{two:?}"
        );
        let cards: Vec<AnchoredCard> = (0..64)
            .map(|k| {
                let a = k as f32 * 0.31;
                AnchoredCard {
                    at: [200.0 + 140.0 * a.cos(), 200.0 + 140.0 * a.sin()],
                    size: [180.0 + (k % 3) as f32 * 20.0, 44.0 + (k % 4) as f32 * 12.0],
                    side: None,
                    carried: None,
                }
            })
            .collect();
        let places = anchored(&RULE, &cards);
        for (i, a) in places.iter().enumerate() {
            assert!(
                from_disc(*a, cards[i].size) >= 168.0 - 0.05,
                "card {i} keeps clear of the face: {a:?}"
            );
            for (j, b) in places.iter().enumerate().skip(i + 1) {
                assert!(
                    apart((*a, cards[i].size), (*b, cards[j].size), RULE.gap),
                    "cards {i} and {j} overlap: {a:?} {b:?}"
                );
            }
        }
        assert_eq!(places, anchored(&RULE, &cards), "deterministic");
    }
}

#[cfg(test)]
mod tests {
    fn packed(sizes: &[[f64; 2]]) -> [f64; 2] {
        let positions = gather_offsets(sizes);
        assert_eq!(positions, gather_offsets(sizes));
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for (i, p) in positions.iter().enumerate() {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k] - sizes[i][k] * 0.5);
                hi[k] = hi[k].max(p[k] + sizes[i][k] * 0.5);
            }
            for (j, q) in positions.iter().enumerate().take(i) {
                assert!(
                    (0..2).any(|k| {
                        (p[k] - q[k]).abs() >= (sizes[i][k] + sizes[j][k]) * 0.5 + 24.0 - 1e-7
                    }),
                    "overlap between {i} at {p:?} and {j} at {q:?}"
                );
            }
        }
        assert!((lo[0] + hi[0]).abs() < 1e-7 && (lo[1] + hi[1]).abs() < 1e-7);
        [hi[0] - lo[0], hi[1] - lo[1]]
    }

    #[test]
    fn gathered_elements_pack_their_actual_sides_around_the_centre() {
        assert!(gather_offsets(&[]).is_empty());
        assert_eq!(
            gather_offsets(&[[100.0, 40.0]]),
            vec![[0.0, 0.0]],
            "a single element lands on the centre"
        );
        assert_eq!(packed(&[[100.0, 40.0]; 3]), [100.0, 168.0]);
        let mut mixed = vec![[1200.0, 430.0], [205.0, 719.0]];
        mixed.extend(
            (0..160).map(|i| [37.5 + (i * 71 % 193) as f64, 65.25 + (i * 37 % 153) as f64]),
        );
        let [width, height] = packed(&mixed);
        assert!(width < 4000.0 && height < 4000.0, "{width} × {height}");
    }

    #[test]
    fn gathered_rectangles_form_a_compact_disc_even_when_they_are_wide() {
        let rectangles = [[196.0, 56.0]; 257];
        let [width, height] = packed(&rectangles);
        assert!(width.max(height) < 1.2 * width.min(height));
        let radius = (257.0 * 220.0 * 80.0 / std::f64::consts::PI).sqrt();
        for [x, y] in gather_offsets(&rectangles) {
            assert!(x.hypot(y) < radius + 220.0);
        }
    }

    use super::*;

    fn card(order: u32, h: f32) -> Card {
        Card {
            order,
            group: [NO_GROUP, NO_GROUP],
            size: [200.0, h],
        }
    }

    #[test]
    fn a_grid_places_cards_in_order_and_a_taller_card_pushes_the_line_below() {
        let a = Arrangement::grid(2, 200.0, 16.0);
        let cards = [card(2, 60.0), card(0, 60.0), card(1, 60.0)];
        let s = arrange(&a, &cards);
        assert_eq!(s[1].expect("slot").centre, [12.0 + 100.0, 12.0 + 30.0]);
        assert_eq!(
            s[2].expect("slot").centre,
            [12.0 + 216.0 + 100.0, 12.0 + 30.0]
        );
        assert_eq!(s[0].expect("slot").centre[1], 12.0 + 60.0 + 16.0 + 30.0);
        let grown = [card(2, 60.0), card(0, 60.0), card(1, 120.0)];
        let s2 = arrange(&a, &grown);
        assert_eq!(
            s2[0].expect("slot").centre[1] - s[0].expect("slot").centre[1],
            60.0
        );
        let s3 = arrange(&a, &[card(0, 10.0)]);
        assert_eq!(s3[0].expect("slot").size[1], 48.0);
    }

    #[test]
    fn groups_place_each_band_after_the_titles() {
        let a = Arrangement::Groups {
            columns: 1,
            card_width: 200.0,
            gap: 10.0,
            inset: 12.0,
            x: vec!["A".into(), "B".into()],
            y: vec!["1".into()],
            x_rightward: true,
            y_downward: true,
        };
        let cards = [
            Card {
                order: 0,
                group: [1, 0],
                size: [200.0, 50.0],
            },
            Card {
                order: 1,
                group: [0, 0],
                size: [200.0, 50.0],
            },
        ];
        let s = arrange(&a, &cards);
        let b = s[0].expect("slot");
        let a0 = s[1].expect("slot");
        assert_eq!(
            a0.centre,
            [
                12.0 + groups::ROW_TITLES + 100.0,
                12.0 + groups::COLUMN_TITLES + 25.0
            ]
        );
        assert_eq!(
            b.centre[0] - a0.centre[0],
            200.0 + groups::BAND_GAP,
            "column group B to the right of A"
        );
        assert!(
            arrange(&Arrangement::Graph(Default::default()), &cards)
                .iter()
                .all(Option::is_none)
        );
    }

    #[test]
    fn graph_seeds_spread_a_batch_around_the_owner_without_overlap() {
        let sizes = vec![[280.0f32, 112.0]; 200];
        let seeds = graph_seeds([1_000.0, -500.0], &sizes, 24.0);
        assert_eq!(seeds.len(), 200);
        assert_eq!(
            seeds,
            graph_seeds([1_000.0, -500.0], &sizes, 24.0),
            "deterministic"
        );
        let mean = seeds.iter().fold([0.0, 0.0], |a, s| {
            [a[0] + s[0] / 200.0, a[1] + s[1] / 200.0]
        });
        assert!(
            (mean[0] - 1_000.0).abs() < 60.0 && (mean[1] + 500.0).abs() < 60.0,
            "{mean:?}"
        );
        let mut nearest = f64::INFINITY;
        for i in 0..seeds.len() {
            for j in i + 1..seeds.len() {
                nearest = nearest.min(
                    ((seeds[i][0] - seeds[j][0]).powi(2) + (seeds[i][1] - seeds[j][1]).powi(2))
                        .sqrt(),
                );
            }
        }
        assert!(nearest > 112.0, "nearest {nearest}");
    }
}
