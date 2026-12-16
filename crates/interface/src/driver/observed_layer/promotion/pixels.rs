//! An independent visibility check for the exact triangles submitted to Stage.
//! Rasterize IDs and tints at pixel centres, using the camera's reversed depth.
use super::*;

const OBSERVED: u32 = 0xffffd15e;
const PROXY: u32 = 0xff8fe271;
const UNCOVERED: u32 = 0xff49aeff;
type Point = [f32; 3];

fn project(view: &ScaleView, p: Point) -> Point {
    let [x, y, z, w]: [f32; 4] = std::array::from_fn(|i| {
        let [a, b, c, d] = view.projection;
        a[i] * p[0] + b[i] * p[1] + c[i] * p[2] + d[i]
    });
    assert!(w >= view.near);
    [(1. + x / w) * 0.5 * view.size[0] as f32,
        (1. + y / w) * 0.5 * view.size[1] as f32, z / w]
}

fn edge(a: Point, b: Point, p: Point) -> f32 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Pixel {
    depth: f32,
    id: u32,
    tint: u32,
}

fn visible(view: &ScaleView) -> Vec<Pixel> {
    let [width, height] = view.size.map(|x| x as usize);
    let mut image = vec![Pixel::default(); width * height];
    for item in view.instances.iter() {
        let points: Vec<Point> = item.mesh.vertices.iter().map(|v| {
            project(view, std::array::from_fn(|i| {
                let row = &item.model[4 * i..];
                let [x, y, z] = v.pos;
                (item.cell[i] - view.cell[i]) as f32 * 64. + row[3] - view.off[i]
                    + x * row[0] + y * row[1] + z * row[2]
            }))
        }).collect();
        for indices in item.mesh.indices.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|i| points[indices[i] as usize]);
            let area = edge(a, b, c);
            if area.abs() < 1e-7 {
                continue;
            }
            let span = |k: usize, bound: usize| {
                let lo = a[k].min(b[k]).min(c[k]).floor() as usize;
                let hi = a[k].max(b[k]).max(c[k]).ceil() as usize;
                lo..hi.min(bound)
            };
            for y in span(1, height) {
                for x in span(0, width) {
                    let p = [x as f32 + 0.5, y as f32 + 0.5, 0.];
                    let [u, v, w] = [edge(b,c,p), edge(c,a,p), edge(a,b,p)].map(|s| s / area);
                    if u.min(v).min(w) < 0. {
                        continue;
                    }
                    let depth = u*a[2] + v*b[2] + w*c[2];
                    let pixel = &mut image[y * width + x];
                    if depth > pixel.depth {
                        *pixel = Pixel { depth, id: item.index, tint: item.tint };
                    }
                }
            }
        }
    }
    image
}

#[test]
fn projected_pixels_pick_and_contact_move_together_across_cameras_zoom_reopen_and_undo() {
    let mut session = Session::open().unwrap();
    let original = session.source.survey.proxies[0].at_m;
    let mut counts = Vec::new();
    for overhead in [false, true] {
        if overhead {
            session.act(Action::Camera).unwrap();
        }
        let mut close_pixels = 0;
        for coarse in [false, true] {
            if session.book.coarse != coarse {
                session.act(Action::Detail).unwrap();
            }
            let before = session.act(Action::Reopen).unwrap();
            let source = visible(&before.view);
            assert_eq!(before.view.instances.iter().filter(|i| i.tint == OBSERVED).count(),
                if coarse { 16 } else { 64 });
            assert!(source.iter().any(|p| p.tint == OBSERVED));
            assert!(source.iter().all(|p| p.tint != PROXY && p.tint != UNCOVERED));

            let moved = session.act(Action::Edit(Edit::West)).unwrap();
            assert!(moved.status.contains("pick at source false"));
            let view = &moved.view;
            let scene = &session.book.branches[session.book.active].scene;
            let contacts: Vec<_> = scene.contacts().collect();
            assert_eq!(contacts.len(), 1);
            let proxy = contacts[0];
            assert_eq!(proxy.occurrence, session.source.occurrence);
            assert_eq!(proxy.at_m, [original[0] - 1., original[1], original[2]]);
            assert_eq!(proxy.suppressed, session.source.ids);
            let solids: Vec<_> = view.instances.iter().filter(|i| i.tint == PROXY).collect();
            assert_eq!(solids.len(), 1);
            assert!(!view.instances.iter().any(|i| i.tint == OBSERVED));
            let pixels = visible(view);
            assert!(pixels.iter().all(|p| p.tint != OBSERVED));
            assert!(pixels.iter().any(|p| p.tint == UNCOVERED));
            let count = pixels.iter().filter(|p| p.tint == PROXY).count();
            if coarse {
                assert!(count < close_pixels);
            } else {
                close_pixels = count;
            }
            let [x, y, z] = project(view, std::array::from_fn(|i| {
                let h = if i == 2 { 0.5 * proxy.extent_m[2] } else { 0. };
                (proxy.at_m[i] + h) as f32 - view.cell[i] as f32 * 64. - view.off[i]
            }));
            let centre = pixels[y as usize * view.size[0] as usize + x as usize];
            assert_eq!((centre.id, centre.tint), (solids[0].index, PROXY));
            assert!(centre.depth > z && centre.depth <= 1.);
            assert_eq!(session.act(Action::Reopen).unwrap().view, moved.view);
            let restored = session.act(Action::Undo).unwrap();
            assert!(restored.status.contains("pick at source true"));
            assert_eq!(restored.view, before.view);
            assert_eq!(visible(&restored.view), source);
            counts.push((overhead, coarse, count, centre.depth));
        }
    }
    println!("GEIST_PROJECTED_PIXELS {counts:?}");
}
