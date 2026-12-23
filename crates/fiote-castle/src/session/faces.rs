//! Faces (Fiote.md, Faces and activity): initials on one of six tints of the theme, a circle for
//! a person and a rounded square for a Fiote, stacked with a ring of the ground between them, and
//! what each one is doing as a mark on its face. Motion is one face's square at a time, at most
//! ten writes a second and eight moving faces, and none with reduced motion.
use super::*;
use lince_content::image::ImageFit;
use lince_content::style::{Align, Dir};
use lince_content::world::{Spin, Stroke};
use lince_controls::theme::Token;
use std::collections::HashMap;

/// The six tints a face takes, mixed from the theme so every theme keeps them apart: a third of
/// the way from the Sand background, so initials keep 4.5:1 on each in every preset (`tests`).
const TINTS: [u32; 6] = [
    look::mixed(Token::SandBackground, Token::Accent, 5),
    look::mixed(Token::SandBackground, Token::Warning, 5),
    look::mixed(Token::SandBackground, Token::Error, 5),
    look::mixed(Token::SandBackground, Token::Connections, 5),
    look::mixed(Token::SandBackground, Token::ClockEvent, 5),
    look::mixed(Token::SandBackground, Token::ClockOverlap, 5),
];
/// The same tints, lighter, for faces under [`SMALL_FACE`] px: their few-pixel initials have
/// thin strokes that never reach full ink, so the ground keeps more distance from it.
const SMALL_TINTS: [u32; 6] = [
    look::mixed(Token::SandBackground, Token::Accent, 3),
    look::mixed(Token::SandBackground, Token::Warning, 3),
    look::mixed(Token::SandBackground, Token::Error, 3),
    look::mixed(Token::SandBackground, Token::Connections, 3),
    look::mixed(Token::SandBackground, Token::ClockEvent, 3),
    look::mixed(Token::SandBackground, Token::ClockOverlap, 3),
];
/// Below this side, in px (To's and the pickers' 20 px faces), a face takes [`SMALL_TINTS`] and
/// initials half its side.
const SMALL_FACE: f32 = 24.;
/// The most faces moving at once in a Castle.
const MOVING: u32 = 8;
/// One turn of the working arc.
const TURN_S: f64 = 1.6;
/// Stage measures travel in device pixels. Keep the same angular step when
/// zoomed in or on a high-density display, with at least 6 px between writes.
fn arc_step(radius: f32, scale: f32) -> f32 {
    let rate = std::f32::consts::TAU / TURN_S as f32;
    (radius * scale * rate / 10.).max(6.)
}
/// The writing dots light in turn, three times a second.
const DOTS_NS: u64 = 333_000_000;

/// The first byte of the SHA-256 of `data` (FIPS 180-4): what `fiote::config::face` takes a
/// face's tint and hex initials from, so a face made here looks as the Cell's.
fn sha256_first(data: &[u8]) -> u8 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64).wrapping_mul(8)).to_be_bytes());
    for block in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for (k, word) in K.iter().zip(w) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(*k)
                .wrapping_add(word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    h[0].to_be_bytes()[0]
}

/// Each known Fiote's tint (Fiote.md, Faces: one of six, chosen by the hash): in the order the
/// Cell lists the Fiotes, root first, each keeps its hash's tint unless an earlier one has it,
/// then takes the next free one, so up to six Fiotes never share a tint.
#[derive(Default)]
struct FioteTints(RefCell<HashMap<String, u8>>);

/// Takes the Fiotes a status lists (`fiotes[].record`): their tints from now on.
pub(super) fn know_fiotes(w: &mut World, status: &Value) {
    let fiotes = array(&status["fiotes"]);
    if fiotes.is_empty() {
        return;
    }
    let mut used = [false; TINTS.len()];
    let mut tints = HashMap::new();
    for f in fiotes {
        let id = text(f, "record");
        if id.is_empty() || tints.contains_key(id) {
            continue;
        }
        let first = usize::from(sha256_first(id.as_bytes())) % TINTS.len();
        let tint = (0..TINTS.len())
            .map(|step| (first + step) % TINTS.len())
            .find(|&t| !used[t])
            .unwrap_or(first);
        used[tint] = true;
        tints.insert(id.to_owned(), tint as u8);
    }
    let known = w.ext::<FioteTints>();
    match known {
        Some(known) => {
            known.0.borrow_mut().extend(tints);
        }
        None => {
            w.set_ext(Rc::new(FioteTints(RefCell::new(tints))));
        }
    }
}

/// Initials and a tint for a face the Cell did not describe, as `fiote::config::face` makes
/// them: the first letters of two words, or two letters of one, else two hex digits of the
/// SHA-256 of `id`, whose first byte also chooses the tint.
fn local(id: &str, name: &str) -> (String, u8) {
    let hash = sha256_first(id.as_bytes());
    let words: Vec<Vec<char>> = name
        .split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_alphabetic()).collect::<Vec<_>>())
        .filter(|w| !w.is_empty())
        .collect();
    let initials: String = match words.as_slice() {
        [first, second, ..] => first[..1]
            .iter()
            .chain(&second[..1])
            .flat_map(|c| c.to_uppercase())
            .collect(),
        [only] if only.len() >= 2 => only[..1]
            .iter()
            .flat_map(|c| c.to_uppercase())
            .chain(only[1..2].iter().flat_map(|c| c.to_lowercase()))
            .collect(),
        _ => format!("{hash:02X}"),
    };
    (initials, hash % 6)
}

/// The corner of a Fiote's face: 6 at 24 px.
fn corner(fiote: bool, size: f32) -> f32 {
    if fiote { size * 6. / 24. } else { size / 2. }
}

/// One face, `size` px: `initials` on tint `tint` (the Cell's; with none, made from `id` and
/// `name`), a rounded square for a Fiote and a circle for a person, named `name`.
#[expect(
    clippy::too_many_arguments,
    reason = "a face's parts as the Cell reports them"
)]
pub(super) fn face(
    w: &mut World,
    parent: NodeIdx,
    id: &str,
    name: &str,
    initials: &str,
    tint: u8,
    fiote: bool,
    size: f32,
) -> NodeIdx {
    draw(w, parent, id, name, initials, tint, fiote, size, None)
}

/// A participant's face, `size` px: their picture when they have one, over their initials.
pub(super) fn of(w: &mut World, parent: NodeIdx, person: &Person, size: f32) -> NodeIdx {
    draw(
        w,
        parent,
        &person.id,
        &person.name,
        &person.initials,
        person.tint,
        person.fiote(),
        size,
        person.picture.as_deref(),
    )
}

/// Pictures read whole at most this large.
const PICTURE_BYTES: u64 = 1 << 20;

/// [`face`], with the picture at `picture` over the initials: clipped to the face's shape, and
/// the initials show where it is still on its way or failed to load.
#[expect(
    clippy::too_many_arguments,
    reason = "a face's parts as the Cell reports them"
)]
fn draw(
    w: &mut World,
    parent: NodeIdx,
    id: &str,
    name: &str,
    initials: &str,
    tint: u8,
    fiote: bool,
    size: f32,
    picture: Option<&str>,
) -> NodeIdx {
    let (shown, tint) = if initials.is_empty() {
        local(id, name)
    } else {
        (initials.to_owned(), tint)
    };
    // A known Fiote's tint is its own among the Fiotes ([`FioteTints`]).
    let known = w.ext::<FioteTints>().filter(|_| fiote);
    let tint = known
        .and_then(|known| {
            let own = known.0.borrow().get(id).copied();
            own
        })
        .unwrap_or(tint);
    let picture = picture.map(str::trim).filter(|s| !s.is_empty());
    let small = size < SMALL_FACE;
    let centred = LayoutStyle::row()
        .fixed(size, size)
        .align(Align::Centre, Align::Centre);
    let n = w.node(
        parent,
        NodeKind::Box,
        if picture.is_some() {
            LayoutStyle {
                dir: Dir::Free,
                ..LayoutStyle::default()
            }
            .fixed(size, size)
        } else {
            centred
        },
        Visual {
            fill: if small {
                SMALL_TINTS[usize::from(tint) % SMALL_TINTS.len()]
            } else {
                TINTS[usize::from(tint) % TINTS.len()]
            },
            radius: corner(fiote, size),
            ..Visual::NONE
        },
    );
    let letters = if picture.is_some() {
        w.node(n, NodeKind::Box, centred, Visual::NONE)
    } else {
        n
    };
    w.label(
        letters,
        LayoutStyle::default(),
        look::text(
            if small {
                (size * 0.5).round()
            } else {
                (size * 0.42).round().max(8.)
            },
            look::INK,
        ),
        &shown,
    );
    if let Some(source) = picture {
        let frame = w.node(
            n,
            NodeKind::Box,
            LayoutStyle::default().fixed(size, size).clip(),
            Visual {
                radius: corner(fiote, size),
                ..Visual::NONE
            },
        );
        let fill = LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.));
        let image = if source.starts_with('/') {
            let key = w.ext::<Pictures>().and_then(|p| (p.0)(w, source));
            key.map(|key| w.image(frame, fill, Visual::NONE, key, ImageFit::Fill))
        } else {
            Some(w.image_source(
                frame,
                fill,
                Visual::NONE,
                source,
                PICTURE_BYTES,
                ImageFit::Fill,
            ))
        };
        // The face is the image others hear of; the picture inside it is not another.
        if let Some(image) = image {
            w.rows.semantics.remove(&image);
        }
    }
    let name: Arc<str> = if name.is_empty() {
        shown.into()
    } else {
        name.into()
    };
    w.semantics(
        n,
        Semantics {
            role: Role::Image,
            name: Some(name.clone()),
            ..Default::default()
        },
    );
    w.rows.handlers.entry(n).or_default().tooltip = Some(name);
    n
}

/// Up to three faces, each `step` px after the last with a 2 px ring of `ground` between them,
/// then "+N" for the rest; each with the mark of what it is doing.
pub(super) fn stack(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    people: &[Person],
    size: f32,
    step: f32,
    ground: u32,
) -> NodeIdx {
    let shown = people.len().min(3);
    let more = people.len() - shown;
    let ring = size + 4.;
    let width = ring + step * shown.saturating_sub(1) as f32 + if more > 0 { 22. } else { 0. };
    let n = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        }
        .fixed(width.max(ring), ring),
        Visual::NONE,
    );
    for (i, person) in people.iter().take(shown).enumerate() {
        let at = LayoutStyle {
            free_pos: [i as f32 * step, 0.],
            dir: Dir::Free,
            ..LayoutStyle::default()
        };
        let edge = w.node(
            n,
            NodeKind::Box,
            at.fixed(ring, ring),
            Visual {
                fill: ground,
                radius: corner(person.fiote(), ring),
                ..Visual::NONE
            },
        );
        let square = w.node(
            edge,
            NodeKind::Box,
            LayoutStyle {
                free_pos: [2., 2.],
                dir: Dir::Free,
                ..LayoutStyle::default()
            }
            .fixed(size, size),
            Visual::NONE,
        );
        let face = of(w, square, person, size);
        // A tooltip makes the face a separate pointer target. In a stack the
        // parent button owns the whole hit area, including the initials.
        // Keep the image name available to accessibility clients.
        if let Some(handler) = w.rows.handlers.get_mut(&face) {
            handler.tooltip = None;
        }
        mark(p, w, square, &person.activity, person.fiote(), size);
    }
    if more > 0 {
        let plus = w.label(
            n,
            LayoutStyle {
                free_pos: [ring + step * shown.saturating_sub(1) as f32 + 2., 0.],
                ..LayoutStyle::row()
            }
            .fixed(20., ring)
            .align(Align::Start, Align::Centre),
            look::text(look::SMALL, SECONDARY),
            &format!("+{more}"),
        );
        w.semantics(
            plus,
            Semantics {
                role: Role::Label,
                name: Some(format!("{more} more").into()),
                ..Default::default()
            },
        );
    }
    n
}

/// The ring around each face of stack `stack` ([`stack`]) in `ground`: the fill of the row under
/// it, so a row under the pointer shows no halo around its faces.
pub(super) fn reground(w: &mut World, stack: NodeIdx, ground: u32) {
    let edges: Vec<NodeIdx> = w
        .rows
        .children(stack)
        .filter(|n| w.rows.kind[*n as usize] == NodeKind::Box)
        .collect();
    for edge in edges {
        let now = w.styles.v_src(w.rows.vstyle[edge as usize]);
        w.set_visual(
            edge,
            Visual {
                fill: ground,
                ..now
            },
        );
    }
}

/// Whether faces keep still: Appearance's reduced motion, or the Fiote character's.
fn still(w: &mut World) -> bool {
    let appearance = w.ext::<ReducedMotion>().is_some_and(|r| (r.0)(w));
    let character = w
        .ext::<crate::character::Character>()
        .is_some_and(|c| w.get(c.preferences).reduced_motion);
    appearance || character
}

/// Takes one of the Castle's moving faces until the scope ends; `false` when eight move.
fn take_motion(p: &Rc<Panel>, w: &mut World) -> bool {
    if p.moving.get() >= MOVING || still(w) {
        return false;
    }
    p.moving.set(p.moving.get() + 1);
    let p = p.clone();
    w.on_cleanup(move |_| p.moving.set(p.moving.get().saturating_sub(1)));
    true
}

/// What a face's owner is doing, over its square: working is an accent arc going round once in
/// 1.6 s, writing three dots lighting in turn, waiting a still accent ring, and a mention, a
/// question or a failure a filled badge with @, ? or !.
fn mark(p: &Rc<Panel>, w: &mut World, square: NodeIdx, activity: &str, fiote: bool, size: f32) {
    match activity {
        "working" => working(p, w, square, size),
        "writing" => writing(p, w, square, size),
        "waiting" => {
            w.node(
                square,
                NodeKind::Box,
                LayoutStyle::default().fixed(size, size),
                Visual {
                    fill: 0,
                    border: 2.,
                    border_colour: look::ACCENT,
                    radius: corner(fiote, size),
                    shadow: None,
                },
            );
        }
        "mentioned" | "asked" | "failed" => {
            let badge = 12.;
            let b = w.node(
                square,
                NodeKind::Box,
                LayoutStyle {
                    free_pos: [size - badge + 2., size - badge + 2.],
                    ..LayoutStyle::row()
                }
                .fixed(badge, badge)
                .align(Align::Centre, Align::Centre),
                Visual {
                    fill: if activity == "failed" {
                        look::DANGER
                    } else {
                        look::ACCENT
                    },
                    radius: badge / 2.,
                    ..Visual::NONE
                },
            );
            let sign = match activity {
                "mentioned" => "@",
                "asked" => "?",
                _ => "!",
            };
            w.label(
                b,
                LayoutStyle::default(),
                look::text(9., look::SURFACE),
                sign,
            );
        }
        _ => (),
    }
}

/// The working arc: a quarter turn of accent round the face, turned by the Stage.
fn working(p: &Rc<Panel>, w: &mut World, square: NodeIdx, size: f32) {
    let side = size + 4.;
    let arc = w.owner_node(
        square,
        NodeKind::Box,
        LayoutStyle {
            free_pos: [-2., -2.],
            ..LayoutStyle::default()
        }
        .fixed(side, side),
        Visual::NONE,
    );
    let centre = side / 2.;
    let radius = centre - 1.;
    w.effect(move |w| {
        let colour = lince_controls::theme::literal(w, look::ACCENT);
        let point = |a: f32| [centre + radius * a.cos(), centre + radius * a.sin()];
        let strokes: Vec<Stroke> = (0..6)
            .map(|i| {
                let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 12.;
                Stroke {
                    a: point(a),
                    b: point(a + std::f32::consts::PI / 12.),
                    width: 2.,
                    colour,
                }
            })
            .collect();
        w.untrack(|w| w.set_strokes(arc, Rc::from(strokes)));
    });
    if take_motion(p, w) {
        // It turns only while the Castle is shown: hidden, it asks for no frame.
        let item = p.item;
        w.effect(move |w| {
            let (level, scale) = w.item_demand(item);
            let on = level == lince_content::vocab::Lod::Live;
            w.untrack(|w| {
                let epoch = w.now_ns;
                w.spin(
                    arc,
                    on.then_some(Spin {
                        pivot: [centre, centre],
                        rate: std::f64::consts::TAU / TURN_S,
                        epoch,
                        radius: centre,
                        step_px: arc_step(centre, scale),
                        upright: false,
                    }),
                );
            });
        });
    }
}

/// The writing dots, under the face's corner, lit one after another.
fn writing(p: &Rc<Panel>, w: &mut World, square: NodeIdx, size: f32) {
    let row = w.node(
        square,
        NodeKind::Box,
        LayoutStyle {
            free_pos: [size - 16., size - 6.],
            ..LayoutStyle::row()
        }
        .fixed(18., 8.)
        .pad(1.)
        .gap(2.)
        .align(Align::Centre, Align::Centre),
        Visual {
            fill: look::SURFACE,
            radius: 4.,
            ..Visual::NONE
        },
    );
    let dots: Vec<NodeIdx> = (0..3)
        .map(|_| {
            w.node(
                row,
                NodeKind::Box,
                LayoutStyle::default().fixed(4., 4.),
                dot(true),
            )
        })
        .collect();
    if !take_motion(p, w) {
        return;
    }
    // They light only while the Castle is shown: hidden, they ask for no frame; shown again, a
    // new round starts and the old one has ended.
    let dots: Rc<[NodeIdx]> = Rc::from(dots);
    let shown = p.shown(w);
    w.effect(move |w| {
        if !w.read(shown) {
            return;
        }
        let alive = Rc::new(Cell::new(true));
        let gone = alive.clone();
        w.on_cleanup(move |_| gone.set(false));
        let dots = dots.clone();
        w.untrack(|w| light(w, dots, 0, alive));
    });
}

fn dot(lit: bool) -> Visual {
    Visual {
        fill: if lit {
            look::ACCENT
        } else {
            look::faded(look::ACCENT, 80)
        },
        radius: 2.,
        ..Visual::NONE
    }
}

fn light(w: &mut World, dots: Rc<[NodeIdx]>, i: usize, alive: Rc<Cell<bool>>) {
    if !alive.get() || !dots.iter().all(|d| w.rows.is_live(*d)) {
        return;
    }
    for (k, d) in dots.iter().enumerate() {
        w.set_visual(*d, dot(k == i));
    }
    w.after(DOTS_NS, move |w| light(w, dots, (i + 1) % 3, alive));
}

/// A message author's face in the shown thread: the participant the thread reports by that name,
/// or one made from the name.
pub(super) fn author(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, name: &str, size: f32) {
    let slot = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::default().fixed(size, size),
        Visual::NONE,
    );
    let panel = p.clone();
    let name = name.to_owned();
    // One's own messages have no face, in shared threads too: the participant the Cell names as
    // the local person (`me`) wrote them. Before it names one, a thread whose only person is the
    // local one has their messages as those no Fiote wrote.
    let person = w.memo(move |w| {
        w.get(panel.redraw);
        let me = w.get(panel.me);
        let data = panel.data.borrow();
        let s = data.as_ref().map(|s| &s.visible);
        let people: Vec<Person> = s
            .map(|s| {
                array(&s["participants"])
                    .iter()
                    .filter_map(|v| serde_json::from_value::<Person>(v.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        let found = people.iter().find(|p| p.name == name).cloned();
        let fiote = found.as_ref().is_some_and(Person::fiote)
            || s.is_some_and(|s| array(&s["fiotes"]).iter().any(|f| text(f, "title") == name));
        match people.iter().find(|p| !me.is_empty() && p.id == me) {
            Some(mine) if mine.name == name => return None,
            Some(_) => (),
            None => {
                let persons = people.iter().filter(|p| !p.fiote()).count();
                if !fiote && !people.is_empty() && persons <= 1 {
                    return None;
                }
            }
        }
        Some(found.unwrap_or_else(|| Person {
            id: name.clone(),
            name: name.clone(),
            ..Person::default()
        }))
    });
    w.effect(move |w| {
        let Some(person) = w.read(person) else { return };
        w.untrack(|w| {
            of(w, slot, &person, size);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::{SMALL_TINTS, TINTS};
    use crate::session::{HOVER, QUIET_EDGE, ROW_HOVER, SECONDARY, SIDE, SIDE_EDGE};
    use lince_controls::look;
    use lince_controls::theme::{self, ColorScheme, SandStyleKind, ThemeSettings};

    #[test]
    fn working_faces_never_request_more_than_ten_writes_per_second() {
        for radius in [12., 14.] {
            for scale in [0.5, 1., 1.25, 2., 4.] {
                let travel = std::f32::consts::TAU * radius * scale / super::TURN_S as f32;
                assert!(travel / super::arc_step(radius, scale) <= 10.000_01);
            }
        }
    }

    /// Relative luminance of an sRGB colour (WCAG).
    fn luminance([r, g, b]: [u8; 3]) -> f64 {
        let linear = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.040_45 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }

    /// The contrast ratio of two colours (1 to 21).
    fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// Fiote.md, Activity at a glance: in each preset theme, as a Fiote Castle draws it (its Ink
    /// is its Sand text), initials keep 4.5:1 on all six tints, a row's bold title and its words
    /// keep 4.5:1 on the sidebar and the words on the page, and the activity badges and their
    /// signs, the waiting ring and the working arc (the accent), the unread dot, the chosen row's
    /// bar and the writing dots keep 3:1 on what they are drawn on. Every pair below its line is
    /// named at once, with its measure; `--nocapture` prints them all.
    #[test]
    fn faces_and_thread_rows_keep_their_contrast_in_every_preset() {
        let placeholder = crate::session::settings::parts::PLACEHOLDER;
        let fixed: [(&str, u32, u32, f64); 17] = [
            ("placeholder on the page", placeholder, look::SAND_FILL, 3.0),
            ("placeholder and typed text", placeholder, look::INK, 1.8),
            (
                "a field's edge on the page",
                QUIET_EDGE,
                look::SAND_FILL,
                3.0,
            ),
            ("a field's edge on the sidebar", SIDE_EDGE, SIDE, 3.0),
            ("bold title on the sidebar", look::INK, SIDE, 4.5),
            ("words on the sidebar", SECONDARY, SIDE, 4.5),
            (
                "title on a row under the pointer",
                look::INK,
                ROW_HOVER,
                4.5,
            ),
            (
                "words on a row under the pointer",
                SECONDARY,
                ROW_HOVER,
                4.5,
            ),
            ("words on a button under the pointer", SECONDARY, HOVER, 4.5),
            ("words on the page", SECONDARY, look::SAND_FILL, 4.5),
            (
                "accent badge and ring on the sidebar",
                look::ACCENT,
                SIDE,
                3.0,
            ),
            ("failure badge on the sidebar", look::DANGER, SIDE, 3.0),
            (
                "accent badge and ring on the page",
                look::ACCENT,
                look::SAND_FILL,
                3.0,
            ),
            (
                "failure badge on the page",
                look::DANGER,
                look::SAND_FILL,
                3.0,
            ),
            ("badge sign on the accent", look::SURFACE, look::ACCENT, 3.0),
            (
                "badge sign on the failure",
                look::SURFACE,
                look::DANGER,
                3.0,
            ),
            (
                "writing dots on their pill",
                look::ACCENT,
                look::SURFACE,
                3.0,
            ),
        ];
        let mut low = Vec::new();
        for scheme in ColorScheme::ALL {
            let table = theme::table(
                &ThemeSettings {
                    scheme,
                    ..Default::default()
                },
                Some(SandStyleKind::Fiote),
                &Default::default(),
            );
            let rgb = |colour: u32| {
                let [r, g, b, alpha] = table.colour(colour).to_le_bytes();
                assert_eq!(alpha, 255, "{scheme:?} {colour:#x} is opaque");
                [r, g, b]
            };
            let tints = TINTS
                .iter()
                .enumerate()
                .map(|(i, tint)| (format!("initials on tint {i}"), look::INK, *tint, 4.5));
            // A 20 px face (To, Who answers): its lighter ground keeps the thin initials apart.
            let small = SMALL_TINTS.iter().enumerate().map(|(i, tint)| {
                (
                    format!("initials on a 20 px face's tint {i}"),
                    look::INK,
                    *tint,
                    4.5,
                )
            });
            let rest = fixed
                .iter()
                .map(|&(what, fore, back, least)| (what.to_owned(), fore, back, least));
            for (what, fore, back, least) in tints.chain(small).chain(rest) {
                let ratio = contrast(rgb(fore), rgb(back));
                println!("{scheme:?}: {what} {ratio:.2}");
                if ratio < least {
                    low.push(format!("{scheme:?}: {what} {ratio:.2} < {least}"));
                }
            }
        }
        assert!(low.is_empty(), "below the line:\n{}", low.join("\n"));
    }

    /// A face made here takes the tint and hex initials the Cell's `fiote::config::face` gives
    /// the same id: the first byte of its SHA-256.
    #[test]
    fn local_faces_hash_as_the_cell_does() {
        // SHA-256("abc") = ba7816bf…, SHA-256("") = e3b0c442…, and a message past one block.
        assert_eq!(super::sha256_first(b"abc"), 0xba);
        assert_eq!(super::sha256_first(b""), 0xe3);
        assert_eq!(
            super::sha256_first(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            0x24
        );
        assert_eq!(super::local("abc", "3 !"), ("BA".to_owned(), 0xba % 6));
    }
}
