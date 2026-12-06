//! Card placements by plain arithmetic (design: `05y` §2–§4, the cards of `lince_wire::cards`).
//!
//! The Stage owns the placements of an owner's cards and computes their targets from the owner's
//! arrangement plus each row's order, group and natural size; Content never sends positions. A
//! card that grows makes its line taller and the cards below slide.

use lince_wire::{Arrangement, NO_GROUP, cards::groups};

/// One card as the arrangement sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub order: u32,
    pub group: [u32; 2],
    /// Natural size, logical px.
    pub size: [f32; 2],
}

/// Where a card goes: the centre of its box in the owner's space, and the box's size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub centre: [f32; 2],
    pub size: [f32; 2],
}

/// The targets of `cards` under `arrangement`, in the cards' input order. `Graph` places
/// nothing (Dynamics does): every card keeps `None`.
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

/// Where the cards of a graph arrangement start, before Dynamics moves them: a sunflower
/// (golden-angle) spiral around `centre`, card `k` at radius ∝ √k, so `n` cards cover a disc
/// about `spread` times the area of their boxes with their clearance, evenly and without
/// overlap at the start. Deterministic: the same batch starts the same way.
pub fn graph_seeds(centre: [f64; 2], sizes: &[[f32; 2]], clearance: f64) -> Vec<[f64; 2]> {
    const GOLDEN: f64 = 2.399_963_229_728_653;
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

/// The group index along one axis: `NO_GROUP` (and anything past the titles) is the first band.
fn group_of(g: u32, n: usize) -> usize {
    if g == NO_GROUP || g as usize >= n.max(1) {
        0
    } else {
        g as usize
    }
}

/// Rows of `cols` cards in the order of `idx`, from `origin` (top-left); each line as tall as
/// its tallest card, clamped to `[min_h, max_h]`. Returns slots indexed like `idx`.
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

/// Offsets from the centre for gathering elements of these sizes (world units) around a point:
/// slots of a square grid spaced at the largest side plus 24, nearest the centre first (ties by
/// row, then column), taken in order, the whole arrangement centred on its bounding box
/// (`CameraOp::BringHere`, parity CC20–CC21).
pub fn gather_offsets(sizes: &[[f64; 2]]) -> Vec<[f64; 2]> {
    if sizes.is_empty() {
        return Vec::new();
    }
    let step = sizes.iter().map(|s| s[0].max(s[1])).fold(0.0, f64::max) + 24.0;
    let extent = (sizes.len() as f64).sqrt().ceil() as i64;
    let mut slots: Vec<(i64, i64)> = (-extent..=extent)
        .flat_map(|y| (-extent..=extent).map(move |x| (x, y)))
        .collect();
    slots.sort_unstable_by_key(|&(x, y)| (x * x + y * y, y, x));
    let mut pos: Vec<[f64; 2]> = slots
        .into_iter()
        .take(sizes.len())
        .map(|(x, y)| [x as f64 * step, y as f64 * step])
        .collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for (s, p) in sizes.iter().zip(&pos) {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k] - s[k] * 0.5);
            hi[k] = hi[k].max(p[k] + s[k] * 0.5);
        }
    }
    let c = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
    for p in &mut pos {
        p[0] -= c[0];
        p[1] -= c[1];
    }
    pos
}

/// One card of an anchored arrangement (`Arrangement::Anchored`): its point and its size, in the
/// owner's space, and its side — the unit direction from its point to the card (`None`: away from
/// the owner's centre).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchoredCard {
    pub at: [f32; 2],
    pub size: [f32; 2],
    pub side: Option<[f32; 2]>,
    /// Where a settled card has been carried by its anchor. Keep that place when it is clear.
    pub carried: Option<[f32; 2]>,
}

/// The owner's disc and the distances of an anchored arrangement, in the owner's space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchoredRule {
    pub centre: [f32; 2],
    pub radius: f32,
    /// Least distance between a card's box and the disc.
    pub clearance: f32,
    /// Distance from a card's point to the card, along its side.
    pub reach: f32,
    /// Least distance between two cards.
    pub gap: f32,
}

/// The centres of anchored cards, in their input order. Start at each card's carried centre or
/// `reach` from its point on its chosen side. Push it away from the owner's centre until its box
/// is `clearance` beyond the disc. In order, a card that comes
/// within `gap` of one placed before it steps away along the axis of least overlap, and one that
/// finds no place in 32 steps takes the first free place on a spiral around it. The same input
/// gives the same places. O(n²) box tests for n cards (a few dozen).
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

    /// The least distance from the disc's centre to the box.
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
    #[test]
    fn gathered_elements_fill_the_nearest_slots_and_one_lands_on_the_centre() {
        use super::gather_offsets;
        assert!(gather_offsets(&[]).is_empty());
        assert_eq!(
            gather_offsets(&[[100.0, 40.0]]),
            vec![[0.0, 0.0]],
            "a single element lands on the centre"
        );
        let p = gather_offsets(&[[100.0, 40.0], [100.0, 40.0], [100.0, 40.0]]);
        assert_eq!(p.len(), 3);
        for (a, b) in p.iter().zip(p.iter().skip(1)) {
            assert!(
                (a[0] - b[0]).abs() >= 124.0 - 1e-9 || (a[1] - b[1]).abs() >= 124.0 - 1e-9,
                "24 apart at least: {p:?}"
            );
        }
        assert_eq!(
            p,
            gather_offsets(&[[100.0, 40.0], [100.0, 40.0], [100.0, 40.0]])
        );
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
