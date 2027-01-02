use super::*;
use lince_content::{
    rows::{NodeIdx, NodeKind, Role, Semantics, ValueSpec},
    style::{
        Dir, LayoutStyle as Layout,
        Sizing::{Fill, Fit, Fixed},
        Visual,
    },
    text::keys::keysym,
    world::{BodyHit, ShellEvent},
};
use lince_controls::look;
use lince_wire::ValuePhase;

const INK: u32 = look::INK;
const MINT: u32 = look::ACCENT;
const SUB: u32 = look::MUTED;
const PAGE: usize = 7;

fn block(w: &mut World, parent: NodeIdx, l: Layout) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        l,
        Visual {
            fill: look::PANEL,
            radius: 12.,
            border: 1.,
            border_colour: look::BORDER,
            ..Visual::NONE
        },
    )
}

fn free(x: f32, y: f32) -> Layout {
    Layout {
        free_pos: [x, y],
        ..Layout::column()
    }
}
fn button(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    h: &Rc<Surface>,
    f: impl Fn(&Rc<Surface>, &mut World) + 'static,
) {
    let h = h.clone();
    let c = h.clone();
    let n = look::button(w, parent, label, move |w| f(&c, w));
    w.set_visual(
        n,
        Visual {
            fill: look::CONTROL_FILL,
            radius: 7.,
            ..Visual::NONE
        },
    );
    observe(w, n, &h, false);
    let style = w.styles.intern_text(look::text(13., INK));
    w.set_text_style(n, style);
}

fn metres(m: f64) -> String {
    if m >= 1e16 {
        format!("{:.3} ly", m / 9.4607304725808e15)
    } else if m >= 1e10 {
        format!("{:.3} au", m / 149597870700.)
    } else if m >= 1000. {
        format!("{:.2} km", m / 1000.)
    } else if m >= 1. {
        format!("{m:.3} m")
    } else if m >= 0.0001 {
        format!("{:.3} mm", 1000. * m)
    } else {
        format!("{m:.3e} m")
    }
}

fn tool_input(w: &mut World, root: NodeIdx, h: &Rc<Surface>) {
    let slot = w.node(
        root,
        NodeKind::Box,
        Layout::default().w(Fill(1.)).h(Fill(1.)),
        Visual::NONE,
    );
    w.semantics(
        slot,
        Semantics {
            role: Role::Image,
            name: Some("Spatial workspace".into()),
            ..Default::default()
        },
    );
    let c = h.clone();
    let a = w.rows.handlers.entry(slot).or_default();
    a.value = Some((
        ValueSpec {
            axes: [true; 2],
            steps: [0; 2],
            thumb: None,
        },
        Rc::new(move |w, _, p, phase| {
            if phase == ValuePhase::End {
                c.select(w, p);
                c.refresh(w);
            }
        }),
    ));
    a.focusable = true;
    let c = h.clone();
    a.key_mods = Some(Rc::new(move |w, _, key, _, _| {
        if key == keysym::ESCAPE {
            stop(&c, w);
            true
        } else {
            false
        }
    }));
    w.hit_dirty.insert(h.item);
}

fn stop(h: &Rc<Surface>, w: &mut World) {
    h.stop();
    if h.placing.take().is_some() || h.brush.take().is_some() {
        w.set(h.message, String::new());
    }
    h.remember();
    h.refresh(w);
    w.set(h.menu, Menu::None);
}
fn back(h: &Rc<Surface>, w: &mut World) {
    let previous = h.history.borrow_mut().pop_back();
    if let Some(v) = previous.filter(|v| v.node < h.data.borrow().nodes.len()) {
        if let Some(index) = h
            .data
            .borrow()
            .destinations
            .iter()
            .position(|d| d.view.node == v.node)
        {
            h.index.set(index);
        }
        h.approach(w, v);
    } else {
        h.go(w, h.index.get().saturating_sub(1))
    }
}
fn next(h: &Rc<Surface>, w: &mut World) {
    let len = h.data.borrow().destinations.len();
    h.go(w, (h.index.get() + 1) % len);
}

fn toggle(w: &mut World, h: &Surface, page: Menu) {
    if h.placing.take().is_some() || h.brush.take().is_some() {
        w.set(h.message, String::new());
    }
    let current = w.peek(h.menu);
    w.set(
        h.menu,
        if current == Some(page) {
            Menu::None
        } else {
            page
        },
    );
}

fn observe(w: &mut World, node: NodeIdx, h: &Rc<Surface>, corner: bool) {
    let handler = w.rows.handlers.entry(node).or_default();
    let old = handler.hover.take();
    let h = h.clone();
    handler.hover = Some(Rc::new(move |w, n, over| {
        if let Some(old) = &old {
            old(w, n, over)
        }
        let serial = h.hover.get().wrapping_add(1);
        h.hover.set(serial);
        if over {
            if corner && w.peek(h.menu) == Some(Menu::None) {
                w.set(h.menu, Menu::Navigate)
            }
        } else {
            let c = h.clone();
            w.after(360_000_000, move |w| {
                if c.hover.get() == serial
                    && w.focus.is_none_or(|(id, _)| id != c.item)
                    && w.peek(c.menu) == Some(Menu::Navigate)
                {
                    w.set(c.menu, Menu::None);
                }
            });
        }
    }));
}

fn corner(w: &mut World, root: NodeIdx, h: &Rc<Surface>) {
    let n = w.node(
        root,
        NodeKind::Box,
        free(0., 0.).fixed(30., 30.),
        Visual::NONE,
    );
    let c = h.clone();
    look::make_button(w, n, Some("Earth settings".into()), move |w| {
        w.set(c.menu, Menu::Navigate)
    });
    observe(w, n, h, true);
    let c = h.clone();
    w.effect(move |w| {
        let width = w.item_size(c.item)[0];
        w.set_layout(n, free((width - 30.).max(0.), 0.).fixed(30., 30.));
        let focused = w.focus_tracked() == Some(n);
        if focused && w.peek(c.menu) == Some(Menu::None) {
            w.set(c.menu, Menu::Navigate)
        }
        let open = w.get(c.menu) != Menu::None;
        let count = if open || focused { 18 } else { 0 };
        w.set_strokes(
            n,
            (0..count)
                .map(|y| lince_content::world::Stroke {
                    a: [30., y as f32 + 0.5],
                    b: [12. + y as f32, y as f32 + 0.5],
                    width: 1.,
                    colour: MINT,
                })
                .collect(),
        );
    });
}

fn readings(w: &mut World, panel: NodeIdx, h: &Rc<Surface>) {
    let c = h.clone();
    look::value_label(
        w,
        panel,
        Layout::default(),
        13.,
        INK,
        "Spatial position",
        move |w| {
            w.get(c.generation);
            let data = c.data.borrow();
            let v = c.camera.borrow();
            let i = c.index.get().min(data.destinations.len() - 1);
            let name = &data.destinations[i].name;
            let mode = if c.moving.get() {
                "Moving".to_string()
            } else {
                format!("{:?}", v.travel)
            };
            if let Some(g) = ground::Ground::at(&data, &v)
                && !data.diorama(v.node)
            {
                let [lat, lon, alt] = g.at;
                let location = if (lat - 51.1789).hypot((lon + 1.8262) * 0.63) < 0.006 {
                    "Stonehenge".to_string()
                } else if (lat + 30.04740).hypot((lon + 51.17429) * 0.866) < 0.17 {
                    "Porto Alegre".into()
                } else {
                    "Earth".into()
                };
                let clearance = alt - c.support(lat, lon, alt);
                let distance = if v.travel == Travel::Orbit {
                    format!(" · orbit {}", metres(v.distance))
                } else {
                    String::new()
                };
                return format!("{:02} / {}   {location}   ·   {mode}\n{lat:.5}°   {lon:.5}°\nHeight {} MSL · clear {}{distance}",i+1,data.destinations.len(),metres(alt),metres(clearance)).into();
            }
            format!(
                "{:02} / {}   {}   ·   {}   {}",
                i + 1,
                data.destinations.len(),
                name,
                mode,
                metres(v.distance)
            )
            .into()
        },
    );
    let c = h.clone();
    look::value_label(
        w,
        panel,
        Layout::default(),
        12.,
        SUB,
        "Map coverage",
        move |w| {
            w.get(c.generation);
            c.earth.borrow().coverage.clone().into()
        },
    );
    credits(w, panel);
    let row = look::row(w, panel, 4.);
    for (name, url) in [
        ("OSM", "https://www.openstreetmap.org/copyright"),
        ("VersaTiles", "https://versatiles.org/sources/"),
        ("Elevation", "https://mapterhorn.com/attribution/"),
        ("CC BY", "https://creativecommons.org/licenses/by/4.0/"),
    ] {
        button(w, row, name, h, move |h, w| {
            if let Err(error) = crate::sands::open_in_browser(url) {
                w.set(h.message, error);
            }
        });
    }
}

fn credits(w: &mut World, panel: NodeIdx) {
    look::label(
        w,
        panel,
        12.,
        SUB,
        "© OpenStreetMap contributors · ODbL\nMapterhorn · NASA Blue Marble · Copernicus\nSentinel-2 adapted under CC BY 4.0\nOrthophotos · VersaTiles sources",
    );
}

fn menu(w: &mut World, area: NodeIdx, host: &Rc<Surface>, kind: Menu) {
    let h = host;
    let [width, height] = w.item_size(h.item);
    let mut layout = free((width - 378.).max(4.), 28.)
        .w(Fixed((width - 36.).clamp(210., 358.)))
        .h(Fit)
        .gap(6.)
        .pad(12.)
        .scroll_y();
    layout.max[1] = (height - 164.).max(126.);
    let panel = w.node(
        area,
        NodeKind::Scroll,
        layout,
        Visual {
            fill: look::PANEL,
            radius: 12.,
            border: 1.,
            border_colour: look::BORDER,
            ..Visual::NONE
        },
    );
    observe(w, panel, h, false);
    {
        let row = look::row(w, panel, 6.);
        button(w, row, "All tools", h, |h, w| w.set(h.menu, Menu::Navigate));
        button(w, row, "Close", h, |h, w| w.set(h.menu, Menu::None));
    }
    match kind {
        Menu::Navigate => {
            commands(w, panel, h, true);
            readings(w, panel, h);
            let row = look::row(w, panel, 4.);
            look::label(
                w,
                row,
                12.,
                SUB,
                &format!("Look sensitivity  {:.2}×", h.sensitivity.get()),
            );
            for (label, step) in [("Look −", 0.8), ("Look +", 1.25)] {
                button(w, row, label, h, move |h, w| {
                    h.sensitivity
                        .set((h.sensitivity.get() * step).clamp(0.25, 3.));
                    h.save_choices(w);
                    h.refresh(w);
                    w.set_always(h.menu, Menu::Navigate)
                });
            }
            use lince_wire::scale::SurfaceAlignment::*;
            look::label(
                w,
                panel,
                12.,
                SUB,
                "New Sands · height from the working plane",
            );
            let row = look::row(w, panel, 4.);
            for (mode, name) in [(Upright, "Upright"), (Ground, "Ground"), (Free, "Free")] {
                let label = if mode == h.alignment.get() {
                    format!("✓ {name}")
                } else {
                    name.into()
                };
                button(w, row, &label, h, move |h, w| {
                    h.alignment.set(mode);
                    h.save_choices(w);
                    h.refresh(w);
                    w.set_always(h.menu, Menu::Navigate);
                });
            }
        }
        Menu::Destinations(page) => {
            let s = h.data.borrow();
            let row = look::row(w, panel, 5.);
            let pages = s.destinations.len().div_ceil(PAGE);
            look::label(
                w,
                row,
                14.,
                MINT,
                &format!("Destinations   {} / {pages}", page + 1),
            );
            if page > 0 {
                button(w, row, "‹", h, move |h, w| {
                    w.set(h.menu, Menu::Destinations(page - 1))
                });
            }
            if page + 1 < pages {
                button(w, row, "›", h, move |h, w| {
                    w.set(h.menu, Menu::Destinations(page + 1))
                });
            }
            for (i, d) in s
                .destinations
                .iter()
                .enumerate()
                .skip(page * PAGE)
                .take(PAGE)
            {
                button(
                    w,
                    panel,
                    &format!("{:02}   {}", i + 1, d.name),
                    h,
                    move |h, w| h.go(w, i),
                );
            }
        }
        Menu::Grids => {
            look::label(w, panel, 14., MINT, "Reference grids");
            for (i, name) in ["Canvas", "Local metric", "Geographic", "Astronomical"]
                .iter()
                .enumerate()
            {
                let enabled = h.data.borrow().grids[i];
                button(
                    w,
                    panel,
                    &format!("{}   {name}", if enabled { "✓" } else { "○" }),
                    h,
                    move |h, w| {
                        h.edit(w, |s| s.grids[i] = !s.grids[i]);
                        w.set_always(h.menu, Menu::Grids);
                    },
                );
            }
            let markers = h.data.borrow().markers;
            button(
                w,
                panel,
                if markers {
                    "✓   Destination labels"
                } else {
                    "○   Destination labels"
                },
                h,
                |h, w| {
                    h.edit(w, |s| s.markers = !s.markers);
                    w.set_always(h.menu, Menu::Grids);
                },
            );
            look::paragraph(
                w,
                panel,
                13.,
                SUB,
                "The local grid follows the selected object. With it enabled, use Edit to add a shape and click where it should sit on the grid. The canvas grid follows the camera’s reference frame.",
            );
        }
        Menu::Layers => layers(w, panel, h),
        Menu::Portals(i) => portals(w, panel, h, i),
        Menu::Confirm(i) => confirm(w, panel, h, i),
        Menu::Help => {
            look::label(w, panel, 15., MINT, "Free navigation");
            look::paragraph(
                w,
                panel,
                14.,
                INK,
                "Walk through a door or select its entrance. Scroll or use + and − to zoom. Drag to orbit. Click a shape to measure it, then use Focus.\n\nW A S D move. Q and E change height. Arrows turn. Walk follows local gravity. In walking mode, drag to look around.\n\nDouble Space switches between Fly and Walk. Hold Space to climb in Fly. Double-tap and hold forward for 3× speed. While moving, Shift raises speed and Ctrl lowers it by 20% every 300 ms.\n\nEdit the selected object or save the current camera as a destination. Space jumps on foot. Use the workspace toolbar for Walk, Fly and Orbit.",
            );
        }
        Menu::Edit => editor(w, panel, h),
        Menu::None => {}
    }
}

fn editor(w: &mut World, panel: NodeIdx, h: &Rc<Surface>) {
    let v = h.camera.borrow().clone();
    let i = v.selected.unwrap_or(v.node);
    let data = h.data.borrow();
    let node = &data.nodes[i];
    look::label(w, panel, 14., MINT, &node.name);
    let name = look::input(
        w,
        panel,
        Layout::default().w(Fill(1.)),
        "Destination name",
        "",
        64,
    );
    button(w, panel, "Save destination", h, move |h, w| {
        let label = w.field_text(name).unwrap_or_default().trim().to_string();
        let view = h.camera.borrow().clone();
        h.edit(w, |s| {
            s.destinations.push(Destination {
                name: if label.is_empty() {
                    format!("View {}", s.destinations.len() + 1)
                } else {
                    label
                },
                view,
            })
        });
    });
    let mut fields = vec![];
    for (title, xyz) in [
        ("Position · m", node.position),
        ("Dimensions · m", node.size),
        ("Pitch, yaw, roll · °", node.angles),
    ] {
        look::label(w, panel, 12., SUB, title);
        let row = look::row(w, panel, 4.);
        for (axis, value) in ["X", "Y", "Z"].iter().zip(xyz) {
            fields.push(look::input(
                w,
                row,
                Layout::default().w(Fixed(93.)),
                &format!("{title} {axis}"),
                &format!("{value}"),
                48,
            ));
        }
    }
    let row = look::row(w, panel, 4.);
    button(w, row, "Apply", h, move |h, w| {
        let Some(input) = fields
            .iter()
            .map(|n| w.field_text(*n)?.trim().parse::<f64>().ok())
            .collect::<Option<Vec<_>>>()
        else {
            w.set(h.message, "Enter numeric values in all nine fields".into());
            return;
        };
        h.edit(w, |s| {
            let n = &mut s.nodes[i];
            n.position.copy_from_slice(&input[..3]);
            n.size.copy_from_slice(&input[3..6]);
            n.angles.copy_from_slice(&input[6..]);
        });
    });
    if matches!(node.form, Form::Box | Form::Body) {
        button(w, row, "Box / ellipsoid", h, move |h, w| {
            h.edit(w, |s| {
                let n = &mut s.nodes[i];
                n.form = if n.form == Form::Box {
                    Form::Body
                } else {
                    Form::Box
                };
            })
        });
    }
    if let Some((index, z, x)) = h.sample.get()
        && index == i
        && node.heights.get(z).and_then(|r| r.get(x)).is_some()
    {
        for (label, delta) in [("Raise", 8i8), ("Lower", -8)] {
            button(w, row, label, h, move |h, w| {
                h.edit(w, |s| {
                    let sample = &mut s.nodes[i].heights[z][x];
                    *sample = sample.saturating_add_signed(delta);
                });
            });
        }
    }
    let row = look::row(w, panel, 4.);
    for (name, form) in [
        ("Add box", Form::Box),
        ("Add ball", Form::Body),
        ("Add counter", Form::Panel),
    ] {
        button(w, row, name, h, move |h, w| {
            let v = h.camera.borrow().clone();
            let size = v.distance * 0.09;
            let at = V::from_array(v.offset) + navigation::rotation(&v).rotate(V::X) * size * 1.6;
            if !h.data.borrow().grids[1] && ground::Ground::at(&h.data.borrow(), &v).is_some() {
                h.placing.set(Some(form));
                w.set(h.menu, Menu::None);
                w.set(h.message, "Click Earth to pin this object".into());
            } else if h.data.borrow().grids[1] {
                h.placing.set(Some(form));
                w.set(h.menu, Menu::None);
                w.set(
                    h.message,
                    "Click the local grid to place the object · Esc cancels".into(),
                );
            } else {
                insert(w, h, form, v.node, at, size);
            }
        });
    }
    let row = look::row(w, panel, 4.);
    if ground::Ground::at(&h.data.borrow(), &h.camera.borrow()).is_some() {
        button(w, row, "Room", h, |h, w| {
            h.placing.set(Some(Form::Frame));
            w.set(h.menu, Menu::None);
            w.set(
                h.message,
                "Click the ground to place a fixed room with a hinged door and free ball".into(),
            );
        });
        button(w, row, "Reset motion", h, |h, w| {
            h.islands.borrow_mut().clear();
            h.refresh(w);
        });
    }
    for (label, redo) in [("Undo", false), ("Redo", true)] {
        button(w, row, label, h, move |h, _| {
            let _ = h.adder.undo_and_tell(redo);
        });
    }
}

pub(super) fn insert(w: &mut World, h: &Rc<Surface>, form: Form, parent: usize, at: V, size: f64) {
    let next = h.data.borrow().nodes.len();
    h.edit(w, |s| {
        if form == Form::Panel && s.records.is_empty() {
            s.records.push(nucleus::canvas::declaration::space::Note {
                uid: nucleus::new_uid("r"),
                title: "Count".into(),
                quantity: 0,
                text: "Local counter".into(),
            });
        }
        s.nodes.push(Node {
            uid: nucleus::new_uid("r"),
            parent,
            name: format!("Object {next}"),
            position: at.to_array(),
            size: if form == Form::Panel {
                [size * 2., size, 0.025 * size]
            } else {
                [size; 3]
            },
            form,
            record: (form == Form::Panel).then_some(0),
            colour: 0x46cbbb,
            ..Default::default()
        });
    });
    if h.data.borrow().nodes.len() > next {
        h.change(w, |v| v.selected = Some(next));
        w.set_always(h.menu, Menu::Edit);
    }
}

fn mounted(w: &mut World, parent: NodeIdx, h: &Rc<Surface>, width: f32, height: f32) {
    let s = h.data.borrow();
    let v = h.camera.borrow();
    let refs = h.frames(&s, &v);
    let map = h.earth.borrow();
    let focal = 0.5 * height as f64 / (v.fov.to_radians() * 0.5).tan();
    if s.markers && !s.grids[1] {
        let mut occupied: Vec<(f32, f32, f32)> = vec![];
        for (i, target) in s.destinations.iter().enumerate() {
            let t = &target.view;
            if map.range > 0. && s.diorama(t.node) {
                continue;
            }
            let p = refs[t.node].apply(V::from_array(t.offset));
            if p.z >= 0.
                || p.length() > v.distance * 2.5
                || !((12.)..=2e6).contains(&(-p.z / t.distance))
            {
                continue;
            }
            let x = width * 0.5 + (p.x * focal / -p.z) as f32;
            let y = height * 0.5 - (p.y * focal / -p.z) as f32;
            let label = target.name.split(" · ").next().unwrap_or(&target.name);
            let span = 22. + 4. * label.chars().count() as f32;
            if x < span
                || y < 96.
                || x > width - span
                || y > height - 42.
                || occupied
                    .iter()
                    .any(|(a, b, r)| (x - a).abs() < span + r && (y - b).abs() < 42.)
            {
                continue;
            }
            let dir = p.normalize_or_zero();
            if s.nodes.iter().zip(&refs).any(|(n, f)| {
                n.form == Form::Body
                    && navigation::hit(n, f, dir).is_some_and(|d| d < p.length() - t.distance)
            }) {
                continue;
            }
            occupied.push((x, y, span));
            let slot = w.node(
                parent,
                NodeKind::Box,
                free(x - span, y + 5.).w(Fit).h(Fit),
                Visual::NONE,
            );
            button(w, slot, &format!("↗ {label}"), h, move |h, w| h.go(w, i));
            if occupied.len() == 8 {
                break;
            }
        }
    }
    for (i, (n, f)) in s.nodes.iter().zip(&refs).enumerate() {
        let Some(id) = n.record else { continue };
        if map.range > 0. && (s.diorama(i) || f.trans.length() > map.range) {
            continue;
        }
        let p = f.trans;
        if p.z >= 0. || n.size[0] * focal / -p.z < 85. {
            continue;
        }
        let x = width * 0.5 + (p.x * focal / -p.z) as f32;
        let y = height * 0.5 - (p.y * focal / -p.z) as f32;
        if x < 73. || y < 126. || x > width - 73. || y > height - 36. {
            continue;
        }
        let ray = p.normalize_or_zero();
        if map.range > 0. {
            if s.nodes
                .iter()
                .zip(&refs)
                .enumerate()
                .any(|(j, (other, frame))| {
                    j != i
                        && other.mount.is_some()
                        && other.form != Form::Frame
                        && navigation::hit(other, frame, ray).is_some_and(|d| d < p.length() - 0.05)
                })
            {
                continue;
            }
            if let Some(g) = ground::Ground::at(&s, &v)
                && (1..16).any(|j| {
                    let eye = navigation::eye(&v);
                    let q = eye + navigation::rotation(&v).rotate(p * (j as f64 / 16.));
                    let [lat, lon, z] = g.body.geographic(g.frame.inverse().apply(q));
                    z < map.height(&s, &h.terrain.borrow(), lat, lon)
                })
            {
                continue;
            }
        } else if navigation::pick(&s, &v, ray) != Some(i) {
            continue;
        }
        let a = block(
            w,
            parent,
            free(x - 73., y - 28.).w(Fixed(146.)).pad(6.).gap(2.),
        );
        let log = &s.records[id];
        look::label(
            w,
            a,
            13.,
            MINT,
            &format!("{}   {}", log.title, log.quantity),
        );
        let row = look::row(w, a, 4.);
        for (label, by) in [("− 1", -1), ("+ 1", 1)] {
            button(w, row, label, h, move |h, w| {
                h.edit(w, |s| {
                    s.records[id].quantity = s.records[id].quantity.saturating_add(by)
                })
            });
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Panel {
    picture: NodeIdx,
    drawn: Signal<bool>,
    stamp: u64,
}

pub(super) fn attach_surface_views(w: &mut World, h: &Rc<Surface>) {
    let c = h.clone();
    w.on_shell(Rc::new(move |w, event| match *event {
        ShellEvent::DoorReturn {
            output,
            workspace,
            index,
            from,
            pose,
        } if workspace == c.stage => {
            c.return_through(w, output, index, from, pose);
        }
        ShellEvent::DoorObservers {
            workspace,
            ref views,
        } if workspace == c.stage => {
            *c.door_observers.borrow_mut() = views.clone();
            c.refresh(w);
        }
        _ => {}
    }));
    let presented = Cell::new(None);
    let c = h.clone();
    w.effect(move |w| {
        w.get(c.generation);
        let panel = c.panel.get();
        let active = panel.is_some() && w.item_demand(c.item).0 != lince_wire::Lod::Hidden;
        if (!active && c.door_observers.borrow().is_empty()) || w.get(c.visiting).is_some() {
            if let Some(p) = panel {
                w.set(p.drawn, false);
            }
            c.doors.suspend();
            c.earth.borrow_mut().pause();
            c.stop();
            return;
        }
        w.track_theme();
        let [x, y] = w.item_size(c.item);
        let factor = (2048. / x.max(y)).min(1.);
        let size = [x, y].map(|a| (factor * a).round().clamp(1., 2048.) as u32);

        let floor = ground::Ground::at(&c.data.borrow(), &c.camera.borrow())
            .map_or(0., |g| c.height(g.at[0], g.at[1]));
        let plan = earth::Plan::above(
            &c.data.borrow(),
            &c.camera.borrow(),
            f64::from(size[0]) / f64::from(size[1]),
            floor,
            f64::from(size[1]),
        );
        let mut other = Vec::new();
        {
            let observers = c.observers.borrow();
            let doors = c.door_observers.borrow();
            for (observer, door) in observers
                .iter()
                .filter(|_| active && !c.flat.get())
                .map(|o| (o, false))
                .chain(doors.iter().map(|o| (o, true)))
            {
                let camera = if door {
                    let Some(v) = c.through_view(observer.pose) else {
                        continue;
                    };
                    v
                } else {
                    c.observer(observer.pose)
                };
                let floor = ground::Ground::at(&c.data.borrow(), &camera)
                    .map_or(0., |g| c.height(g.at[0], g.at[1]));
                let [x, y] = observer.size;
                let scale = (2048. / x.max(y).max(1) as f64).min(1.);
                let size = [x, y].map(|d| (scale * f64::from(d)).round().max(1.) as u32);
                let view_plan = earth::Plan::above(
                    &c.data.borrow(),
                    &camera,
                    f64::from(size[0]) / f64::from(size[1]),
                    floor,
                    f64::from(size[1]),
                );
                other.push((*observer, camera, size, view_plan));
            }
        }
        if active {
            c.inspect(w, plan.as_ref(), &c.camera.borrow(), size, true);
        }
        if let (Some(surfaces), Some(sh)) = (w.ext::<Surfaces>(), w.ext::<Shared>()) {
            w.untrack(|w| portal::returns(w, &surfaces, &sh));
        }
        if other.is_empty() {
            c.stream(w, plan.as_ref());
        } else {
            let plans = plan
                .iter()
                .filter(|_| active)
                .chain(other.iter().filter_map(|e| e.3.as_ref()))
                .collect::<Vec<_>>();
            let joint = earth::Plan::union(&plans);
            c.stream(w, joint.as_ref());
            let primary_mix = c.earth.borrow().city_mix;
            for (observer, camera, size, plan) in other {
                let primary_frames = std::mem::take(&mut *c.doors.frames.borrow_mut());
                c.earth
                    .borrow_mut()
                    .set_mix(&c.data.borrow().globe, plan.as_ref());
                c.inspect(w, plan.as_ref(), &camera, size, false);
                let view = render::scene(&c, &camera, size, true, plan.as_ref());
                c.submit(w, view, &camera, Some(observer));
                *c.doors.frames.borrow_mut() = primary_frames;
            }
            c.earth.borrow_mut().city_mix = primary_mix;
        }
        let Some(Panel {
            picture,
            drawn,
            stamp,
        }) = panel.filter(|_| active)
        else {
            if let Some(p) = panel {
                w.set(p.drawn, false);
            }
            c.doors.suspend();
            return;
        };
        let first = presented.replace(Some(stamp)) != Some(stamp);
        c.earth
            .borrow_mut()
            .set_mix(&c.data.borrow().globe, plan.as_ref());
        let camera = c.camera.borrow();
        let view = render::scene(&c, &camera, size, first || c.moving.get(), plan.as_ref());
        if c.flat.get() {
            w.update_scale_view(picture, view.clone());
        }
        c.submit(w, view, &camera, None);
        w.set_always(drawn, true);
        if first {
            w.watch_presentation(c.item, stamp);
        }
    });
}

pub(super) fn build(w: &mut World, root: NodeIdx, h: &Rc<Surface>) {
    if let Some(item) = w.items.get_mut(&h.item) {
        item.body = BodyHit::None;
    }
    let area = w.node(
        root,
        NodeKind::Box,
        Layout {
            dir: Dir::Free,
            ..Layout::default()
        }
        .w(Fill(1.))
        .h(Fill(1.))
        .clip(),
        Visual::NONE,
    );
    journey::pins(w, h);
    let picture = w.scale_layer(area, [1280, 720]);
    let c = h.clone();
    let model = w.ext::<Shared>().map(|sh| sh.components.model());
    w.effect(move |w| {
        let flat = model.as_ref().is_some_and(|m| !m.is_spatial(w, c.stage));
        if c.flat.replace(flat) != flat {
            if flat {
                *c.perspective.borrow_mut() = Some(c.camera.borrow().clone());
            } else if let Some(previous) = c.perspective.borrow_mut().take() {
                *c.camera.borrow_mut() = previous;
                c.seek.set(true);
                c.remember();
            }
        }
        w.fill(
            c.item,
            Some(if flat {
                CoverRect::Workspace
            } else {
                CoverRect::Output
            }),
        );
        w.set_layout(
            picture,
            if flat {
                Layout::default().w(Fill(1.)).h(Fill(1.))
            } else {
                Layout::default().fixed(0., 0.)
            },
        );
        c.refresh(w);
    });
    let stamp = lince_wire::now_ns();
    let surface = Rc::downgrade(h);
    w.on_shell(Rc::new(move |w, event| {
        if let ShellEvent::Frame { item, .. } = *event
            && let Some(h) = surface.upgrade()
            && item == h.item
        {
            h.physics(w);
        }
        if let Some(c) = surface.upgrade() {
            match *event {
                ShellEvent::SurfaceAim { workspace, target } if workspace == c.stage => {
                    c.aim(w, target)
                }
                ShellEvent::SurfaceObservers {
                    workspace,
                    ref views,
                } if workspace == c.stage => {
                    *c.observers.borrow_mut() = views.clone();
                    c.refresh(w);
                }
                ShellEvent::SurfaceView {
                    workspace,
                    pose,
                    centre,
                    zoom,
                } if workspace == c.stage => c.update_view(w, pose, centre, zoom),
                ShellEvent::Mode { workspace, edit } if workspace == c.stage => c.editing.set(edit),
                _ => {}
            }
        }
        if let ShellEvent::Presented {
            item, stamp: id, ..
        } = *event
            && id == stamp
            && let Some(h) = surface.upgrade()
            && h.item == item
        {
            h.refresh(w);
        }
    }));
    let drawn = w.signal(false);
    h.panel.set(Some(Panel {
        picture,
        drawn,
        stamp,
    }));
    let c = h.clone();
    w.on_cleanup(move |w| {
        c.panel.set(None);
        c.refresh(w);
    });
    h.refresh(w);
    let area = w.owner_node(
        area,
        NodeKind::Box,
        Layout {
            dir: Dir::Free,
            ..Layout::default()
        }
        .w(Fill(1.))
        .h(Fill(1.)),
        Visual::NONE,
    );
    let tools = w.owner_node(
        area,
        NodeKind::Box,
        Layout {
            dir: Dir::Free,
            ..Layout::default()
        }
        .w(Fill(1.))
        .h(Fill(1.)),
        Visual::NONE,
    );
    let c = h.clone();
    w.effect(move |w| {
        w.get(c.generation);
        w.get(c.menu);
        if c.placing.get().is_some()
            || c.brush.get().is_some()
            || (!c.editing.get() && c.data.borrow().diorama(c.camera.borrow().node))
        {
            tool_input(w, tools, &c);
        }
    });
    let openings = w.signal(Vec::new());
    let c = h.clone();
    w.effect(move |w| {
        if w.get(drawn) && w.get(c.visiting).is_none() && c.placing.get().is_none() {
            let size = w.item_size(c.item);
            w.untrack(|w| mounted(w, area, &c, size[0], size[1]));
            w.set(openings, portal::visible(&c, size));
        } else {
            w.set(openings, Vec::new());
        }
    });
    let c = h.clone();
    w.effect(move |w| {
        let screen = w.item_size(c.item);
        let portals = w.get(openings);
        w.untrack(|w| {
            for door in &portals {
                portal::mounted(w, area, &c, door, screen);
            }
        });
    });
    corner(w, area, h);
    let notice = w.signal(true);
    w.after(6_000_000_000, move |w| w.set(notice, false));
    let c = h.clone();
    w.effect(move |w| {
        if !w.get(notice) {
            return;
        }
        if w.get(c.menu) != Menu::None || w.get(c.visiting).is_some() {
            w.set(notice, false);
            return;
        }
        let width = w.item_size(c.item)[0];
        let layout = free((width - 306.).max(4.), 28.)
            .w(Fixed((width - 36.).clamp(210., 286.)))
            .h(Fit)
            .gap(5.)
            .pad(10.);
        let card = block(w, area, layout);
        credits(w, card);
        button(w, card, "Map credits and licenses", &c, |h, w| {
            w.set(h.menu, Menu::Navigate)
        });
    });
    let c = h.clone();
    w.effect(move |w| {
        let page = w.get(c.menu);
        if page != Menu::None && w.get(c.visiting).is_none() {
            w.item_size(c.item);
            w.untrack(|w| menu(w, area, &c, page));
        }
    });
    let c = h.clone();
    w.effect(move |w| {
        let text = w.get(c.message);
        let height = w.item_size(c.item)[1];
        if !text.is_empty() {
            let note = block(w, area, free(18., (height - 142.).max(0.)).pad(10.));
            look::label(w, note, 14., INK, &text);
            if text == "Saved in this workspace" {
                let message = c.message;
                w.after(1_800_000_000, move |w| {
                    if w.peek(message).as_deref() == Some("Saved in this workspace") {
                        w.set(message, String::new());
                    }
                });
            }
        }
    });
    visitor(w, area, h);
}

fn commands(w: &mut World, bar: NodeIdx, h: &Rc<Surface>, compact: bool) {
    let row = look::row(w, bar, 4.);
    button(w, row, "Destinations", h, |h, w| {
        toggle(w, h, Menu::Destinations(h.index.get() / PAGE))
    });
    button(w, row, "Back", h, back);
    button(w, row, "Next", h, next);
    button(w, row, "Stop", h, stop);
    button(w, row, "Home", h, |h, w| {
        let index = h
            .data
            .borrow()
            .destinations
            .iter()
            .position(|d| d.name == "Stonehenge")
            .unwrap_or(0);
        h.go(w, index)
    });
    let row = if compact { look::row(w, bar, 4.) } else { row };
    button(w, row, "−", h, |h, w| h.zoom(w, 1.8));
    button(w, row, "+", h, |h, w| h.zoom(w, 1. / 1.8));
    button(w, row, "Focus", h, |h, w| h.focus(w));
    button(w, row, "Edit", h, |h, w| toggle(w, h, Menu::Edit));
    button(w, row, "Grids", h, |h, w| toggle(w, h, Menu::Grids));
    let row = if compact { look::row(w, bar, 4.) } else { row };
    button(w, row, "Layers", h, |h, w| toggle(w, h, Menu::Layers));
    button(w, row, "Portals", h, |h, w| toggle(w, h, Menu::Portals(0)));
    button(w, row, "Help", h, |h, w| toggle(w, h, Menu::Help));
}

fn layers(w: &mut World, panel: NodeIdx, h: &Rc<Surface>) {
    if w.peek(h.pin).flatten().is_some() {
        button(w, panel, "Remove pinned journey", h, |h, w| {
            if !journey::remember(w, h, None) {
                w.set(h.message, "Could not remove this journey".into());
            }
            w.set_always(h.menu, Menu::Layers);
        });
    }
    use earth::Tool;
    let g = h.data.borrow().globe.clone();
    let info = h.earth.borrow();
    let row = look::row(w, panel, 4.);
    button(w, row, "Stonehenge", h, |h, w| {
        h.goto(w, 51.1789, -1.8262, 4., Travel::Walk)
    });
    button(w, row, "Porto Alegre", h, |h, w| {
        h.goto(w, -30.04740, -51.17429, 2400., Travel::Orbit)
    });
    button(w, row, "Alps", h, |h, w| {
        h.goto(w, 45.9765, 7.65825, 6000., Travel::Orbit)
    });
    let row = look::row(w, panel, 4.);
    let lat = look::input(w, row, Layout::default().w(Fixed(88.)), "Latitude", "", 18);
    let lon = look::input(w, row, Layout::default().w(Fixed(88.)), "Longitude", "", 18);
    let height = look::input(
        w,
        row,
        Layout::default().w(Fixed(92.)),
        "Clearance m",
        "",
        14,
    );
    button(w, row, "Go", h, move |h, w| {
        let coord = |n| {
            w.field_text(n)
                .unwrap_or_default()
                .trim()
                .parse::<f64>()
                .ok()
        };
        if let (Some(a), Some(b)) = (coord(lat), coord(lon))
            && a.abs() <= 90.
            && b.abs() <= 180.
        {
            if w.field_text(height)
                .is_none_or(|text| text.trim().is_empty())
            {
                h.goto(w, a, b, 1800., Travel::Orbit);
            } else if let Some(z) = coord(height).filter(|z| (1.68..=100_000_000.).contains(z)) {
                h.goto(
                    w,
                    a,
                    b,
                    z,
                    if z == 1.68 { Travel::Walk } else { Travel::Fly },
                );
            } else {
                w.set(
                    h.message,
                    "Clearance must be 1.68–100,000,000 metres. Leave it empty for orbit.".into(),
                );
            }
        } else {
            w.set(h.message, "Enter a valid latitude and longitude".into());
        }
    });
    let row = look::row(w, panel, 5.);
    for (name, automatic, city) in [
        ("Adaptive", true, false),
        ("Terrain", false, false),
        ("City", false, true),
    ] {
        let label = if automatic == g.automatic && (automatic || city == g.city) {
            format!("✓ {name}")
        } else {
            name.into()
        };
        button(w, row, &label, h, move |h, w| {
            h.prefer(w, |s| {
                s.globe.automatic = automatic;
                s.globe.city = city;
            });
            w.set_always(h.menu, Menu::Layers);
        });
    }
    let row = look::row(w, panel, 4.);
    for (i, name, on) in [
        (0, "Relief", g.relief),
        (1, "Street names", g.labels),
        (2, "Fog", g.fog),
        (3, "Symbols", g.symbols),
    ] {
        let label = if on {
            format!("✓ {name}")
        } else {
            name.into()
        };
        button(w, row, &label, h, move |h, w| {
            if i == 0 {
                h.edit(w, |s| s.globe.relief = !on);
            } else {
                h.prefer(w, |s| match i {
                    1 => s.globe.labels = !on,
                    2 => s.globe.fog = !on,
                    _ => s.globe.symbols = !on,
                });
            }
            w.set_always(h.menu, Menu::Layers);
        });
    }
    let row = look::row(w, panel, 5.);
    button(
        w,
        row,
        if g.tagged_heights {
            "✓ Heights"
        } else {
            "○ Heights"
        },
        h,
        move |h, w| {
            h.prefer(w, |s| {
                s.globe.tagged_heights = !s.globe.tagged_heights;
                if s.globe.tagged_heights {
                    s.globe.buildings = true;
                }
            });
            w.set_always(h.menu, Menu::Layers);
        },
    );
    for (building, title, enabled) in [
        (true, "Footprints", g.buildings),
        (false, "Places", g.places),
    ] {
        button(
            w,
            row,
            &format!("{} {title}", if enabled { "✓" } else { "○" }),
            h,
            move |h, w| {
                h.prefer(w, |s| {
                    if building {
                        s.globe.buildings = !enabled
                    } else {
                        s.globe.places = !enabled
                    }
                });
                w.set_always(h.menu, Menu::Layers);
            },
        );
    }
    look::label(
        w,
        panel,
        13.,
        SUB,
        &format!(
            "View distance · {}   /   Detail · z{}",
            if g.range == 0 {
                format!("Auto ({})", metres(info.range))
            } else {
                metres(f64::from(g.range))
            },
            g.detail
        ),
    );
    let row = look::row(w, panel, 4.);
    for (title, range) in [
        ("Auto", 0),
        ("500 m", 500),
        ("5 km", 5000),
        ("25 km", 25000),
        ("100 km", 100000),
    ] {
        button(w, row, title, h, move |h, w| {
            h.prefer(w, |s| s.globe.range = range);
            w.set_always(h.menu, Menu::Layers);
        });
    }
    let row = look::row(w, panel, 4.);
    for (title, detail) in [("Coarse", 10), ("Local", 14), ("Street", 18)] {
        button(w, row, title, h, move |h, w| {
            h.prefer(w, |s| s.globe.detail = detail);
            w.set_always(h.menu, Menu::Layers);
        });
    }
    look::label(
        w,
        panel,
        13.,
        SUB,
        "Paint or sculpt · click a spot on Earth",
    );
    button(w, panel, "Floor · Topology editor", h, |h, w| {
        if let Some(open) = w.ext::<lince_component_hosts::FloorEditor>() {
            w.set(h.menu, Menu::None);
            (open.0)(w, h.stage);
        }
    });
    let profile = h.profile.get();
    let row = look::row(w, panel, 3.);
    let radius = h.radius.get();
    button(
        w,
        row,
        &if radius == 0. {
            "Auto size".into()
        } else {
            format!("{radius} m")
        },
        h,
        move |h, w| {
            h.radius.set(if radius < 1. {
                1.
            } else if radius < 1000. {
                radius * 10.
            } else {
                0.
            });
            w.set_always(h.menu, Menu::Layers);
        },
    );
    button(
        w,
        row,
        if profile.aspect == 1. {
            "Round"
        } else {
            "Oval"
        },
        h,
        move |h, w| {
            h.profile.set(earth::BrushProfile {
                aspect: if profile.aspect == 1. { 0.35 } else { 1. },
                ..profile
            });
            w.set_always(h.menu, Menu::Layers);
        },
    );
    button(
        w,
        row,
        &format!("{}°", profile.heading_deg),
        h,
        move |h, w| {
            h.profile.set(earth::BrushProfile {
                heading_deg: (profile.heading_deg + 30.) % 180.,
                ..profile
            });
            w.set_always(h.menu, Menu::Layers);
        },
    );
    button(
        w,
        row,
        &format!("Soft {}%", (profile.feather * 100.).round()),
        h,
        move |h, w| {
            h.profile.set(earth::BrushProfile {
                feather: if profile.feather >= 1. {
                    0.125
                } else {
                    (profile.feather * 2.).min(1.)
                },
                ..profile
            });
            w.set_always(h.menu, Menu::Layers);
        },
    );
    let row = look::row(w, panel, 3.);
    for (name, tool) in [
        ("Photo", Tool::Terrain),
        ("Streets", Tool::City),
        ("Raise", Tool::Raise),
        ("Dig", Tool::Lower),
        ("Tunnel", Tool::Tunnel),
    ] {
        button(w, row, name, h, move |h, w| {
            h.brush.set(Some(tool));
            w.set(h.menu, Menu::None);
            w.set(h.message, format!("{name} · click the ground, Esc cancels"));
        });
    }
    if !g.strokes.is_empty() {
        button(w, panel, "Undo last stroke", h, |h, w| {
            h.edit(w, |s| {
                s.globe.strokes.pop();
            });
            w.set_always(h.menu, Menu::Layers);
        });
    }
    let row = look::row(w, panel, 4.);
    button(
        w,
        row,
        if info.online {
            "Use local data only"
        } else {
            "Enable visible downloads"
        },
        h,
        |h, w| {
            let online = !h.earth.borrow().online;
            earth::configure(w, h, move |s| s.online = online);
        },
    );
    if let Some(src) = w.ext::<earth::Sources>()
        && let Some(settings) = src.2.borrow().as_ref()
    {
        let access = settings.earth;
        for (size, name) in [(256, "256 MB"), (1024, "1 GB"), (4096, "4 GB")] {
            button(w, row, name, h, move |h, w| {
                earth::configure(w, h, move |s| s.storage_megabytes = size)
            });
        }
        look::label(
            w,
            panel,
            12.,
            SUB,
            &format!(
                "Cache {} MB · OSM z{} · imagery z{} · {} archives",
                settings.storage_megabytes,
                settings.max_zoom.min(14),
                lince_map::source::photo_limit(settings.max_zoom).min(g.detail),
                settings.archives.len()
            ),
        );
        let row = look::row(w, panel, 4.);
        for (i, title, enabled) in [
            (0, "Roads", access.streets),
            (1, "Photos", access.photo),
            (2, "Heights", access.elevation),
            (3, "Metered", access.metered),
        ] {
            button(
                w,
                row,
                &format!("{} {title}", if enabled { "✓" } else { "○" }),
                h,
                move |h, w| {
                    earth::configure(w, h, move |s| match i {
                        0 => s.earth.streets = !enabled,
                        1 => s.earth.photo = !enabled,
                        2 => s.earth.elevation = !enabled,
                        _ => s.earth.metered = !enabled,
                    })
                },
            );
        }
        if access.metered {
            look::label(
                w,
                panel,
                12.,
                SUB,
                "Downloads up to z12 for roads and z9 for photos and heights",
            );
        }
        for file in &settings.archives {
            if let Some(name) = file.file_name() {
                look::label(
                    w,
                    panel,
                    12.,
                    SUB,
                    &format!("Saved · {}", name.to_string_lossy()),
                );
            }
        }
        let server = settings.server.split('/').nth(2).unwrap_or("Map Castle");
        look::label(
            w,
            panel,
            12.,
            SUB,
            &format!("Visible tile coordinates → {server} / VersaTiles"),
        );
    }
    look::label(
        w,
        panel,
        12.,
        SUB,
        if info.online {
            "Choose sources and save regions in Map Castle."
        } else {
            "Offline · saved tiles and bundled regions"
        },
    );
    look::label(
        w,
        panel,
        12.,
        SUB,
        &format!(
            "Loaded {} · cancelled {} · retries {}\nDecoded {:.1} MB · peak {:.1} MB · 64 MB limit",
            info.completed,
            info.cancelled,
            info.retries,
            info.resident() as f64 / 1048576.,
            info.peak as f64 / 1048576.
        ),
    );
    for survey in &g.surveys {
        look::label(
            w,
            panel,
            12.,
            SUB,
            &format!(
                "{} · {} · {} m MSL grid · {}",
                survey.source, survey.acquired, survey.pitch_m, survey.licence
            ),
        );
    }
    if !info.status.is_empty() {
        let status = if info.online {
            info.status.as_str()
        } else {
            "Coverage ends outside saved regions"
        };
        look::label(w, panel, 12., SUB, status);
    }
    let row = look::row(w, panel, 4.);
    look::label(
        w,
        row,
        13.,
        SUB,
        &format!("Look · {}×", h.sensitivity.get()),
    );
    for (name, k) in [("−", 0.5), ("+", 2.)] {
        button(w, row, name, h, move |h, w| {
            h.sensitivity.set((h.sensitivity.get() * k).clamp(0.25, 3.));
            h.save_choices(w);
            h.refresh(w);
            w.set_always(h.menu, Menu::Layers);
        });
    }
}

fn portals(w: &mut World, panel: NodeIdx, h: &Rc<Surface>, i: usize) {
    use lince_sync::{field, value};
    let s = h.data.borrow();
    let doors = &s.globe.entrances;
    button(
        w,
        panel,
        if h.previews.get() {
            "Hide doorway previews"
        } else {
            "Show doorway previews"
        },
        h,
        move |h, w| {
            h.previews.set(!h.previews.get());
            if !h.previews.get() {
                h.doors.clear();
            }
            h.save_choices(w);
            h.refresh(w);
            w.set_always(h.menu, Menu::Portals(i));
        },
    );
    let row = look::row(w, panel, 4.);
    button(w, row, "Previous", h, move |h, w| {
        w.set(h.menu, Menu::Portals(i.saturating_sub(1)))
    });
    let n = doors.len();
    if i + 1 < n {
        button(w, row, "Next", h, move |h, w| {
            w.set(h.menu, Menu::Portals(i + 1))
        });
    }
    if n < 32 {
        button(w, row, "New here", h, move |h, w| {
            w.set_always(h.menu, Menu::Portals(n))
        });
    }
    let v = h.camera.borrow();
    let g = ground::Ground::at(&s, &v);
    let at = g.as_ref().map_or([0.; 3], |g| g.at);
    let mut door = doors.get(i).cloned().unwrap_or_else(|| portal::Entrance {
        name: "Square".into(),
        target: "square".into(),
        two_sided: false,
        manual_only: false,
        one_way: false,
        organ: String::new(),
        site: [at[0], at[1]],
        heading: 0.,
        arrival: [0.; 3],
        exit_heading: 0.,
        width: 2.2,
        height: 3.,
        radius: 800.,
        reveal: 14.,
        depth: 2,
    });
    if i >= n {
        let Some(g) = g else {
            look::label(w, panel, 13., INK, "Go to a location on Earth first");
            return;
        };
        let frame = g.frame.compose(&g.body.site(g.at));
        let dir = frame
            .inverse()
            .apply_vector(navigation::rotation(&v).rotate(V::Z));
        door.heading = dir.x.atan2(dir.z).to_degrees();
        let [lat, lon, _] = g.body.geographic(
            g.frame
                .inverse()
                .apply(frame.apply(-V::new(dir.x, 0., dir.z).normalize_or_zero() * 5.)),
        );
        door.site = [lat, lon];
    }
    look::label(
        w,
        panel,
        13.,
        MINT,
        &format!(
            "Door {}  ·  {:.5}°, {:.5}°",
            i + 1,
            door.site[0],
            door.site[1]
        ),
    );
    let name = field(w, panel, "Name", &door.name, 128);
    let organ = field(w, panel, "Organ · blank for local", &door.organ, 128);
    let dest = field(w, panel, "Workspace ID or square", &door.target, 128);
    if let Some(sh) = w.ext::<Shared>() {
        let feed = sh.feed.borrow();
        let row = look::row(w, panel, 4.);
        for ws in feed
            .workspaces
            .iter()
            .filter(|ws| ws.pid != h.pid && ws.trashed.is_none() && ws.stage.is_some())
            .take(3)
        {
            let uid = ws.pid.ulid();
            let label = ws.name.clone();
            button(
                w,
                row,
                &ws.name.chars().take(10).collect::<String>(),
                h,
                move |_, w| {
                    w.set_field_text(dest, &uid);
                    w.set_field_text(organ, "");
                    w.set_field_text(name, &label);
                },
            );
        }
    }
    let row = look::row(w, panel, 4.);
    let modes = [
        (door.manual_only, "Manual only"),
        (door.two_sided, "Both sides"),
        (!door.one_way, "Return"),
    ]
    .map(|(on, name)| {
        let sig = w.signal(on);
        w.effect(move |w| {
            let on = w.get(sig);
            look::button(
                w,
                row,
                &format!("{} {name}", if on { "✓" } else { "○" }),
                move |w| w.set(sig, !on),
            );
        });
        sig
    });
    let [x, y, z] = door.arrival;
    let at = field(w, panel, "Arrival X Y Z", &format!("{x} {y} {z}"), 90);
    let links = look::row(w, panel, 4.);
    button(w, links, "This Earth", h, move |h, w| {
        w.set_field_text(dest, &h.pid.ulid());
        w.set_field_text(organ, "");
        w.set_field_text(name, "Earth");
    });
    button(w, links, "Porto Alegre", h, move |h, w| {
        w.set_field_text(dest, &h.pid.ulid());
        w.set_field_text(organ, "");
        w.set_field_text(name, "Porto Alegre");
        w.set_field_text(at, "-30.03953 -51.17429 24");
        w.set(modes[2], false);
    });
    let span = field(
        w,
        panel,
        "Width · height · heading",
        &format!("{} {} {}", door.width, door.height, door.heading),
        64,
    );
    let exit = field(
        w,
        panel,
        "Exit heading °",
        &door.exit_heading.to_string(),
        24,
    );
    let bounds = field(
        w,
        panel,
        "Reveal m · radius · depth 0–2",
        &format!("{} {} {}", door.reveal, door.radius, door.depth),
        64,
    );
    let row = look::row(w, panel, 4.);
    button(w, row, "Save", h, move |h, w| {
        let triple = |node| -> Option<[f64; 3]> {
            value(w, node)
                .split_whitespace()
                .map(str::parse::<f64>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?
                .try_into()
                .ok()
        };
        let (Some(arrival), Some([width, height, heading]), Some([reveal, radius, depth])) =
            (triple(at), triple(span), triple(bounds))
        else {
            w.set(
                h.message,
                "Enter three space-separated numbers per row".into(),
            );
            return;
        };
        let Ok(exit_heading) = value(w, exit).trim().parse::<f64>() else {
            w.set(h.message, "Enter the exit heading in degrees".into());
            return;
        };
        let e = portal::Entrance {
            exit_heading,
            name: value(w, name).trim().into(),
            target: value(w, dest).trim().into(),
            organ: value(w, organ).trim().into(),
            arrival,
            width,
            height,
            heading,
            reveal,
            radius,
            depth: depth as u8,
            manual_only: w.peek(modes[0]).unwrap_or(false),
            two_sided: w.peek(modes[1]).unwrap_or(false),
            one_way: !w.peek(modes[2]).unwrap_or(true),
            ..door.clone()
        };
        if !e.valid()
            || depth != f64::from(e.depth)
            || e.organ.is_empty() && e.target != "square" && Pid::from_ulid(&e.target).is_none()
        {
            w.set(
                h.message,
                "Check workspace ID, dimensions, reveal distance, radius and depth".into(),
            );
            return;
        }
        h.edit(w, |s| {
            if let Some(old) = s.globe.entrances.get_mut(i) {
                *old = e
            } else {
                s.globe.entrances.push(e)
            }
        });
        w.set(h.menu, Menu::None);
    });
    if let Some(e) = doors.get(i) {
        button(w, row, "Enter", h, move |h, w| h.enter(w, i));
        button(w, row, "Remove", h, move |h, w| {
            h.edit(w, |s| {
                if i < s.globe.entrances.len() {
                    s.globe.entrances.remove(i);
                }
            });
            w.set(h.menu, Menu::None);
        });
        if !e.organ.is_empty() {
            let e = e.clone();
            button(
                w,
                panel,
                if h.doors.approved.borrow().as_ref() == Some(&e) {
                    "Stop nearby previews"
                } else {
                    "Allow nearby previews this session"
                },
                h,
                move |h, w| {
                    h.doors.clear();
                    let allow = h.doors.approved.borrow().as_ref() != Some(&e);
                    *h.doors.approved.borrow_mut() = allow.then(|| e.clone());
                    h.refresh(w);
                    w.set(h.menu, Menu::None);
                },
            );
        }
    }
    look::paragraph(
        w,
        panel,
        13.,
        SUB,
        "Walk through the opening or press F while looking at it. A remote door uses your signed-in Organ session.",
    );
}

fn confirm(w: &mut World, panel: NodeIdx, h: &Rc<Surface>, i: usize) {
    let Some(e) = h.data.borrow().globe.entrances.get(i).cloned() else {
        return;
    };
    look::label(w, panel, 15., MINT, &e.name);
    look::paragraph(
        w,
        panel,
        13.,
        INK,
        &format!(
            "Join {} on {}? Participants may see your presence.",
            e.target, e.organ
        ),
    );
    button(w, panel, "Join workspace", h, move |h, w| {
        w.set(h.menu, Menu::None);
        if h.data.borrow().globe.entrances.get(i) != Some(&e)
            || w.item_demand(h.item).0 == lince_wire::Lod::Hidden
        {
            w.set(
                h.message,
                "This entrance changed. Approach it again.".into(),
            );
            return;
        }
        w.set(h.visiting, Some(e.clone()));
    });
    button(w, panel, "Cancel", h, |h, w| w.set(h.menu, Menu::None));
}

fn visitor(w: &mut World, area: NodeIdx, h: &Rc<Surface>) {
    let h = h.clone();
    w.effect(move |w| {
        let Some(e) = w.get(h.visiting) else { return };
        if w.item_demand(h.item).0 == lince_wire::Lod::Hidden
            || !h.data.borrow().globe.entrances.contains(&e)
        {
            w.set(h.visiting, None);
            return;
        }
        let panel = block(
            w,
            area,
            free(0., 0.).w(Fill(1.)).h(Fill(1.)).gap(6.).pad(22.).clip(),
        );
        let row = look::row(w, panel, 8.);
        button(w, row, "Return to Earth", &h, |h, w| {
            w.set(h.visiting, None)
        });
        look::label(w, row, 15., MINT, &format!("{}  ·  {}", e.name, e.organ));
        let exit = h.clone();
        let at = [e.arrival[0] as f32, e.arrival[1] as f32, e.radius as f32];
        lince_sync::workspace::visit(w, panel, h.item, e.organ, e.target, at, move |w| {
            w.set(exit.visiting, None);
            w.set(
                exit.message,
                "Workspace unavailable. Check the Organ session and your access.".into(),
            );
        });
    });
}

pub(super) fn hosted_areas(w: &mut World) {
    use lince_content::vocab::{Visible, layer};
    use lince_wire::screen::ScreenPin;

    let open = Rc::new(Cell::new(None::<(ItemId, u8)>));
    let close = {
        let open = open.clone();
        Rc::new(move |w: &mut World| {
            if let Some((item, _)) = open.take() {
                w.modal(item, false);
                w.remove(&[item]);
            }
        })
    };
    w.on_shell(Rc::new(move |w, ev| {
        if let ShellEvent::WorkspaceActive { workspace, .. } = ev
            && open.get().is_some_and(|(_, stage)| stage != *workspace)
        {
            close(w);
        }
        let ShellEvent::VisitWorkspace { workspace, target } = ev else {
            return;
        };
        if open.get().is_some() || w.location.workspace != *workspace {
            return;
        }
        let Some(item) = w.alloc_item() else { return };
        open.set(Some((item, *workspace)));
        let target = target.clone();
        let cancel = close.clone();
        w.declare(
            item,
            "Hosted workspace",
            Rc::new(move |w, _, root| {
                let panel = block(
                    w,
                    root,
                    Layout::column()
                        .w(Fill(1.))
                        .h(Fill(1.))
                        .pad(14.)
                        .gap(10.)
                        .scroll_y(),
                );
                let joined = w.signal(false);
                let failed = w.signal(false);
                let bar = look::row(w, panel, 8.);
                let back = cancel.clone();
                let leave = look::button(w, bar, "Return to workspace", move |w| back(w));
                let back = cancel.clone();
                look::on_key(w, leave, move |w, _, key, _| {
                    if key != keysym::ESCAPE {
                        return false;
                    }
                    back(w);
                    true
                });
                w.set_focus(Some(leave));
                let link = target.clone();
                look::paragraph(
                    w,
                    panel,
                    15.,
                    MINT,
                    &format!("{} on {}", link.target, link.organ),
                );
                w.effect(move |w| {
                    if w.get(failed) {
                        look::label(
                            w,
                            panel,
                            14.,
                            INK,
                            "Workspace unavailable. Check your Organ session and access.",
                        );
                    } else if !w.get(joined) {
                        let [x, y, z] = link.position;
                        look::paragraph(
                            w,
                            panel,
                            14.,
                            INK,
                            &format!(
                                "Join at ({x}, {y}, {z})? Participants may see your presence."
                            ),
                        );
                        look::button(w, panel, "Join workspace", move |w| w.set(joined, true));
                    } else {
                        let [x, y, _] = link.position;
                        lince_sync::workspace::visit(
                            w,
                            panel,
                            item,
                            link.organ.to_string(),
                            link.target.to_string(),
                            [x as f32, y as f32, 800.],
                            move |w| w.set(failed, true),
                        );
                    }
                });
            }),
            DeclareAt {
                workspace: *workspace,
                pose: Pose::flat(0., 0.),
                size: [750., 620.],
                layer: layer::MENU,
            },
        );
        w.pin(
            item,
            Some(ScreenPin {
                anchor: [0.5, 0.5],
                offset: [0., 0.],
                scale: 1.,
            }),
        );
        w.set_visible(item, Visible::Shown(true));
        w.modal(item, true);
        w.build_item(item);
    }));
}
