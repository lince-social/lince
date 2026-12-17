//! Faces (Fiote.md, Faces and activity): initials on one of six tints of the theme, a circle for
//! a person and a rounded square for a Fiote, stacked with a ring of the ground between them, and
//! what each one is doing as a mark on its face. Motion is one face's square at a time, at most
//! ten writes a second and eight moving faces, and none with reduced motion.
use super::*;
use lince_content::image::ImageFit;
use lince_content::style::{Align, Dir};
use lince_content::world::{Spin, Stroke};
use lince_controls::theme::Token;

/// The six tints a face takes, mixed from the theme so every theme keeps them apart.
const TINTS: [u32; 6] = [
    look::mixed(Token::SandBackground, Token::Accent, 6),
    look::mixed(Token::SandBackground, Token::Warning, 6),
    look::mixed(Token::SandBackground, Token::Error, 6),
    look::mixed(Token::SandBackground, Token::Connections, 6),
    look::mixed(Token::SandBackground, Token::ClockEvent, 6),
    look::mixed(Token::SandBackground, Token::ClockOverlap, 6),
];
/// The most faces moving at once in a Castle.
const MOVING: u32 = 8;
/// One turn of the working arc.
const TURN_S: f64 = 1.6;
/// The arc's travel between writes, in device px: about eight writes a second at 24 px.
const STEP_PX: f32 = 6.0;
/// The writing dots light in turn, three times a second.
const DOTS_NS: u64 = 333_000_000;

/// Initials and a tint for a face the Cell did not describe, as `fiote::config::face` makes
/// them: the first letters of two words, or two letters of one, else two hex digits of a hash of
/// `id` (here FNV-1a, where the Cell uses SHA-256).
fn local(id: &str, name: &str) -> (String, u8) {
    let hash = id
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
        .to_le_bytes()[0];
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
    let picture = picture.map(str::trim).filter(|s| !s.is_empty());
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
            fill: TINTS[usize::from(tint) % TINTS.len()],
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
        look::text((size * 0.42).round().max(8.), look::INK),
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
        of(w, square, person, size);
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
        let epoch = w.now_ns;
        w.spin(
            arc,
            Some(Spin {
                pivot: [centre, centre],
                rate: std::f64::consts::TAU / TURN_S,
                epoch,
                radius: centre,
                step_px: STEP_PX,
                upright: false,
            }),
        );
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
    let alive = Rc::new(Cell::new(true));
    let gone = alive.clone();
    w.on_cleanup(move |_| gone.set(false));
    light(w, Rc::from(dots), 0, alive);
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
