use lince_content::{
    image::{ImageFit, ImageKey},
    reactive::RtExt,
    style::{LayoutStyle, Visual},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_world::{math::DVec3 as V, site::sun_direction};
use serde::Deserialize;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};
const SIZE: [u32; 2] = [240, 160];
#[derive(Deserialize)]
struct Body {
    centre: [f64; 3],
    radius: f64,
}
#[derive(Deserialize)]
struct Globe {
    a: f64,
    b: f64,
    site: [f64; 2],
    ball_diameter: f64,
    outer: Option<Body>,
}
fn basis(lat: f64, lon: f64) -> [V; 3] {
    let (s, c) = lat.to_radians().sin_cos();
    let (slon, clon) = lon.to_radians().sin_cos();
    [
        V::new(-slon, clon, 0.),
        V::new(-s * clon, -s * slon, c),
        V::new(c * clon, c * slon, s),
    ]
}
fn ecef(g: &Globe, lat: f64, lon: f64, h: f64) -> V {
    let z = basis(lat, lon)[2];
    let n = g.a / (1. - (1. - (g.b / g.a).powi(2)) * z.z * z.z).sqrt();
    V::new(
        (n + h) * z.x,
        (n + h) * z.y,
        (n * (g.b / g.a).powi(2) + h) * z.z,
    )
}
fn latlon(g: &Globe, p: V) -> [f64; 2] {
    let r = p.x.hypot(p.y);
    let lat = (p.z / (g.b * g.b)).atan2(r / (g.a * g.a));
    [lat.to_degrees(), p.y.atan2(p.x).to_degrees()]
}
fn ray_ellipsoid(g: &Globe, o: V, d: V) -> Option<f64> {
    let normalise = |p: V| V::new(p.x / g.a, p.y / g.a, p.z / g.b);
    let p = normalise(o);
    let v = normalise(d);
    let a = v.dot(v);
    let b = p.dot(v);
    let c = p.dot(p) - 1.;
    let disc = b * b - a * c;
    if disc < 0. {
        return None;
    }
    let q = -b - b.signum() * disc.sqrt();
    let mut hits = [q / a, c / q];
    hits.sort_by(f64::total_cmp);
    hits.into_iter().find(|t| t.is_finite() && *t > 0.)
}
fn ball(o: V, d: V, c: V, r: f64) -> Option<f64> {
    let v = c - o;
    let t = v.dot(d);
    let h2 = r * r - (v - d * t).length_squared();
    if h2 < 0. {
        return None;
    }
    let h = h2.sqrt();
    [t - h, t + h].into_iter().find(|t| *t > 0.)
}
fn slab(o: V, d: V, lo: [f64; 3], hi: [f64; 3]) -> Option<f64> {
    let (mut t0, mut t1) = (0f64, f64::INFINITY);
    let o = o.to_array();
    let d = d.to_array();
    for i in 0..3 {
        if d[i].abs() < 1e-15 {
            if o[i] < lo[i] || o[i] > hi[i] {
                return None;
            }
        } else {
            let a = (lo[i] - o[i]) / d[i];
            let b = (hi[i] - o[i]) / d[i];
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
    }
    (t0 <= t1 && t1 > 0.).then_some(if t0 > 0. { t0 } else { t1 })
}
fn draw(
    g: &Globe,
    lat: f64,
    lon: f64,
    h: f64,
    jd: f64,
    flat: bool,
    crossed_pole: bool,
) -> Result<(Arc<[u8]>, String), String> {
    if !(0.001..=1e12).contains(&h)
        || !(1.0..=1e8).contains(&g.b)
        || g.a < g.b
        || g.a > 1e8
        || g.b / g.a < 0.5
        || !(0.001..=1.).contains(&g.ball_diameter)
        || g.site[0].abs() > 90.
        || g.outer
            .as_ref()
            .is_some_and(|b| b.radius <= 0. || !b.radius.is_finite())
    {
        return Err("Invalid scene, height or ellipsoid axes".into());
    }
    let [se, sn, su] = sun_direction(jd, 0., 0.)?;
    let sun = V::new(su, se, sn);
    let [mut east, mut north, up] = basis(lat, lon);
    // The coordinate frame reverses both tangent axes at the pole. Carry
    // the camera's heading through the crossing while keeping ENU for the site.
    if crossed_pole {
        east = -east;
        north = -north;
    }
    let anchor = ecef(g, lat, lon, 0.);
    let [site_e, site_n, site_u] = basis(g.site[0], g.site[1]);
    let site = ecef(g, g.site[0], g.site[1], 0.);
    let enu = |v: V| V::new(v.dot(site_e), v.dot(site_n), v.dot(site_u));
    let o = anchor + up * h;
    let local_o = enu(o - site);
    let size = SIZE;
    let mut px = Vec::with_capacity((size[0] * size[1] * 4) as usize);
    let mut horizon = 0;
    let mut small = 0;
    for j in 0..size[1] {
        for i in 0..size[0] {
            let x = (i as f64 + 0.5 - size[0] as f64 / 2.) / size[1] as f64;
            let y = (size[1] as f64 / 2. - j as f64 - 0.5) / size[1] as f64;
            let d = (east * x + north * y - up).normalize_or_zero();
            let mut nearest = f64::INFINITY;
            let mut shade = [12, 19, 35];
            if flat {
                let at = anchor + east * (x * h) + north * (y * h);
                let geo = latlon(g, at);
                let normal = basis(geo[0], geo[1])[2];
                let light = (normal.dot(sun) * 0.7 + 0.3).clamp(0.12, 1.0);
                shade = [
                    (65. * light) as u8,
                    (132. * light) as u8,
                    (173. * light) as u8,
                ];
                nearest = h / (-d.dot(up));
            } else if let Some(t) = ray_ellipsoid(g, o, d) {
                nearest = t;
                let p = o + d * t;
                let geo = latlon(g, p);
                let normal = basis(geo[0], geo[1])[2];
                let light = (0.18 + 0.82 * normal.dot(sun).max(0.)).clamp(0., 1.);
                let grid = geo
                    .iter()
                    .any(|x| (x / 15. - (x / 15.).round()).abs() < 0.009);
                let base = if grid {
                    [120., 185., 166.]
                } else {
                    [63., 139., 152.]
                };
                shade = base.map(|c| (c * light) as u8);
            } else {
                horizon += 1
            }
            let local_d = enu(d);
            for (lo, hi, colour) in [
                ([-3., -2.5, 0.], [3., 2.5, 0.1], [154, 139, 116]),
                ([-3., 2.3, 0.], [3., 2.5, 2.6], [181, 150, 114]),
                ([-3., -2.5, 0.], [-2.8, 2.5, 2.6], [182, 145, 105]),
                ([-0.7, -0.4, 0.7], [0.7, 0.4, 0.76], [126, 81, 59]),
            ] {
                if let Some(t) = slab(local_o, local_d, lo, hi) {
                    if t < nearest {
                        nearest = t;
                        shade = colour
                    }
                }
            }
            let r = g.ball_diameter / 2.;
            if let Some(t) = ball(local_o, local_d, V::new(0., 0., 0.76 + r), r) {
                if t < nearest {
                    nearest = t;
                    shade = [244, 178, 49];
                }
            }
            if let Some(body) = &g.outer {
                if ball(o, d, V::from_array(body.centre), body.radius).is_some_and(|t| t < nearest)
                {
                    shade = [166, 172, 191]
                }
            }
            small += usize::from(shade == [244, 178, 49]);
            px.extend([shade[0], shade[1], shade[2], 255]);
        }
    }
    let img = image::RgbaImage::from_raw(size[0], size[1], px).ok_or("Invalid framebuffer")?;
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok((
        out.into_inner().into(),
        format!(
            "ECEF {:?} m. Ball diameter {:.3} mm, visible in {small} pixels. {horizon} sky pixels; zero relief outside the supplied room (no terrain data). Local solar elevation {:.2}°.",
            anchor.to_array(),
            g.ball_diameter * 1000.,
            up.dot(sun).clamp(-1., 1.).asin().to_degrees()
        ),
    ))
}
const KIND: &str = "place.globe-local";
pub(crate) const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: KIND,
    name: "Travel from globe to room",
    description: "Visit a declared ellipsoid and a measured local room with epoch lighting.",
    size: [750., 600.],
    group: lince_workspace::model::StoreGroup::Castles,
};
pub(crate) const COMPONENTS: crate::store::ComponentKinds = crate::store::ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    seeded: "seeded.globe-local",
    starting: |_| vec![],
    seed_ops: |_, _| vec![],
    forget: |_, _| {},
    declare,
};
fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let saved=settings.iter().find_map(|(k,v)|match v{Value::Text(s)if &**k=="globe.place"=>serde_json::from_str::<[String;4]>(s).ok(),_=>None}).unwrap_or_else(||[r#"{"a":6378137,"b":6356752.314245,"site":[45,179.99],"ball_diameter":0.04,"outer":null}"#.into(),"45 179.99 14500000".into(),"2451545.0".into(),"curved".into()]);
    let crossed = settings
        .iter()
        .any(|(k, v)| &**k == "globe.crossed" && matches!(v, Value::Bool(true)));
    let state = Rc::new(RefCell::new((saved, crossed)));
    let read = state.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            let state = read.borrow();
            vec![
                (
                    Text::from("globe.place"),
                    Value::Text(Text::from(
                        serde_json::to_string(&state.0).unwrap_or_default().as_str(),
                    )),
                ),
                (Text::from("globe.crossed"), Value::Bool(state.1)),
            ]
        }),
    );
    let title = title.to_owned();
    w.add_item(
        item,
        &title.clone(),
        Rc::new(move |w, _, root| {
            let body = look::castle_frame(w, root, &title);
            let saved = state.borrow();
            let heading = Rc::new(Cell::new(saved.1));
            let s = &saved.0;
            let data = look::field(w, body, "Ellipsoid and room", &s[0], 2048);
            let view = look::field(
                w,
                body,
                "Latitude, longitude (degrees), height (m)",
                &s[1],
                150,
            );
            let day = look::field(w, body, "UTC Julian date", &s[2], 50);
            let mode = look::field(w, body, "Surface mode: curved or flat", &s[3], 12);
            drop(saved);
            let picture = w.signal(None::<ImageKey>);
            let status = w.signal(Arc::<str>::from("Show the globe or visit the room."));
            let row = look::wrap_row(w, body);
            let serial = Rc::new(Cell::new(0u64));
            for text in [
                "Show view",
                "Nearer",
                "Farther",
                "Visit room",
                "Cross north pole",
                "Cross dateline",
            ] {
                let s = state.clone();
                let serial = serial.clone();
                let heading = heading.clone();
                look::button(w, row, text, move |w| {
                    let scene = look::field_text(w, data);
                    let epoch = look::field_text(w, day);
                    let mode = look::field_text(w, mode);
                    let raw = look::field_text(w, view);
                    let parse = || -> Result<_, String> {
                        let g: Globe = serde_json::from_str(&scene).map_err(|e| e.to_string())?;
                        let v = raw
                            .split_whitespace()
                            .map(str::parse::<f64>)
                            .collect::<Result<Vec<_>, _>>()
                            .map_err(|e| e.to_string())?;
                        let [mut lat, mut lon, mut h] = v[..] else {
                            return Err("Specify latitude longitude height".into());
                        };
                        match text {
                            "Visit room" => {
                                [lat, lon] = g.site;
                                h = 0.76 + g.ball_diameter + 0.07
                            }
                            "Nearer" => h = (h / 4.).max(0.001),
                            "Farther" => h = (h * 4.).min(1e12),
                            "Cross north pole" => {
                                lat = 89.9;
                                lon += 180.
                            }
                            "Cross dateline" => {
                                lon += 0.05;
                            }
                            _ => {}
                        }
                        if !lat.is_finite()
                            || !lon.is_finite()
                            || !(-90.0..=90.).contains(&lat)
                            || !["curved", "flat"].contains(&mode.as_str())
                        {
                            return Err("Invalid latitude, longitude or mode".into());
                        }
                        lon = (lon + 180.).rem_euclid(360.) - 180.;
                        let jd = epoch.parse::<f64>().map_err(|e| e.to_string())?;
                        Ok((g, lat, lon, h, jd))
                    };
                    let (g, lat, lon, h, jd) = match parse() {
                        Ok(v) => v,
                        Err(e) => {
                            w.set(status, Arc::from(e));
                            return;
                        }
                    };
                    let coord = format!("{lat} {lon} {h}");
                    let crossed = match text {
                        "Visit room" => false,
                        "Show view" if raw != s.borrow().0[1] => false,
                        "Cross north pole" => !heading.get(),
                        _ => heading.get(),
                    };
                    heading.set(crossed);
                    w.set_field_text(view, &coord);
                    let flat = mode == "flat";
                    let n = serial.get().wrapping_add(1);
                    serial.set(n);
                    let serial = serial.clone();
                    let s = s.clone();
                    w.job(
                        move || draw(&g, lat, lon, h, jd, flat, crossed),
                        move |w, r| {
                            if !w.rt.signal_alive(picture.id) || serial.get() != n {
                                return;
                            }
                            match r {
                                Ok((png, msg)) => {
                                    let key = w.image_from_bytes(png);
                                    w.set(picture, Some(key));
                                    w.set(status, Arc::from(msg));
                                    *s.borrow_mut() = ([scene, coord, epoch, mode], crossed);
                                }
                                Err(e) => {
                                    w.set(status, Arc::from(e));
                                }
                            }
                        },
                    );
                });
            }
            look::keyed(
                w,
                body,
                move |w| w.get(picture).into_iter().collect(),
                |w, parent, k| {
                    w.image(
                        parent,
                        LayoutStyle::default().fixed(480., 320.),
                        Visual::NONE,
                        *k,
                        ImageFit::Fill,
                    )
                },
            );
            look::status(w, body, "Geographic view", move |w| w.get(status));
        }),
    );
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    fn globe() -> Globe {
        Globe {
            a: 6378137.,
            b: 6356752.,
            site: [45., 179.99],
            ball_diameter: 0.04,
            outer: None,
        }
    }

    fn rendered(lat: f64, lon: f64, h: f64, crossed: bool) -> image::RgbaImage {
        let (bytes, report) = draw(&globe(), lat, lon, h, 2451545., false, crossed).unwrap();
        assert!(report.contains("no terrain data"));
        image::load_from_memory(&bytes).unwrap().to_rgba8()
    }

    #[test]
    fn recover_diameter_from_the_rendered_silhouette_and_camera_height() {
        let height = 0.87;
        let image = rendered(45., 179.99, height, false);
        let area = image
            .pixels()
            .filter(|p| p.0 == [244, 178, 49, 255])
            .count() as f64;
        // For a sphere touching the table, sin(view half-angle) = r / (height - table - r).
        let projected = (area / std::f64::consts::PI).sqrt();
        let sine = projected / projected.hypot(f64::from(image.height()));
        let diameter_mm = 2000. * (height - 0.76) * sine / (1. + sine);
        assert!((diameter_mm - 40.).abs() <= 0.5, "{diameter_mm} mm");
    }

    #[test]
    fn rendered_horizon_and_pixel_motion_track_adjacent_steps_at_both_seams() {
        for path in [
            [
                (45., 179.925, false),
                (45., 179.975, false),
                (45., -179.975, false),
                (45., -179.925, false),
            ],
            [
                (89.7, 15., false),
                (89.9, 15., false),
                (89.9, -165., true),
                (89.7, -165., true),
            ],
        ] {
            let height = 14_500_000.;
            let frames = path.map(|(lat, lon, crossed)| {
                let camera = ecef(&globe(), lat, lon, height);
                assert!(camera.is_finite());
                (camera, rendered(lat, lon, height, crossed))
            });
            let mut motion = Vec::new();
            for pair in frames.windows(2) {
                let distance = (pair[1].0 - pair[0].0).length();
                let sky = [12, 19, 35, 255];
                let mut horizon = 0;
                let mut pixel_step = 0u64;
                for (a, b) in pair[0].1.pixels().zip(pair[1].1.pixels()) {
                    horizon += usize::from((a.0 == sky) != (b.0 == sky));
                    for i in 0..3 {
                        pixel_step += u64::from(a[i].abs_diff(b[i]));
                    }
                }
                motion.push((distance, horizon, pixel_step));
            }
            let (before, seam, after) = (motion[0], motion[1], motion[2]);
            assert!(before.0 > 0. && (seam.0 / before.0 - 1.).abs() < 1e-4);
            assert!(seam.1 <= before.1.max(after.1) + 4, "{motion:?}");
            assert!(seam.2 <= 2 * before.2.max(after.2) + 128, "{motion:?}");
        }
    }

    #[test]
    fn poles_and_dateline_are_continuous() {
        let g = globe();
        assert!((ecef(&g, 10., 180., 0.) - ecef(&g, 10., -180., 0.)).length() < 1e-7);
        assert!((ecef(&g, 90., 43., 0.) - ecef(&g, 90., 170., 0.)).length() < 1e-7);
        assert!((latlon(&g, ecef(&g, 45., 25., 0.))[0] - 45.).abs() < 1e-10);
    }
}
