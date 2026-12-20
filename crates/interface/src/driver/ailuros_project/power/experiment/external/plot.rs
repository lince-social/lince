//! One axis and one set of communication instants. Dots distinguish
//! coincident series. The cursor reports actual samples without interpolation.
use super::*;
use app::library::draw::{Canvas, blank_png};
use lince_ailuros_project::fmi::thermal::Point;
use lince_content::{
    image::ImageFit,
    style::{LayoutStyle, Visual},
};

const SIZE: [u32; 2] = [380, 168];
const EXTERNAL: [u8; 4] = [255, 171, 67, 255];
const NATIVE: [u8; 4] = [65, 202, 222, 255];
const EDGE: [u8; 4] = [214, 118, 196, 255];

fn range(t: &Trace) -> [f64; 2] {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in &t.points {
        for temp in [Some(p.native_k), p.external_k].into_iter().flatten() {
            lo = lo.min(temp);
            hi = hi.max(temp);
        }
    }
    if hi == lo {
        lo -= 0.001;
        hi += 0.001
    }
    [lo, hi]
}

fn pixels(t: &Trace, index: Option<usize>) -> Arc<[u8]> {
    let mut c = Canvas::new(SIZE);
    let p = &t.points;
    if p.len() < 2 {
        return c.done();
    }
    let [lo, hi] = range(t);
    let start = p[0].at_ns;
    let end = p[p.len() - 1].at_ns;
    let x = |t: u64| 12 + (355. * (t - start) as f64 / (end - start) as f64).round() as i64;
    let y = |k: f64| 152 - (137. * ((k - lo) / (hi - lo)).clamp(0., 1.)).round() as i64;
    for i in 0..=4 {
        let grid = [67, 86, 99, 255];
        let at = 12 + i * 355 / 4;
        let level = 152 - i * 137 / 4;
        c.line([at, 8], [at, 158], grid);
        c.line([8, level], [372, level], grid);
    }
    if let Some(off) = t
        .settings
        .switch_off_ms
        .and_then(|ms| ms.checked_mul(1_000_000))
        .and_then(|dt| start.checked_add(dt))
        .filter(|at| *at < end)
    {
        c.line([x(off), 8], [x(off), 158], EDGE);
    }
    if let Some(point) = index.and_then(|n| p.get(n)) {
        let at = x(point.at_ns);
        c.line([at, 8], [at, 158], [187, 201, 225, 255]);
    }
    for pair in p.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        c.line(
            [x(a.at_ns), y(a.native_k)],
            [x(b.at_ns), y(b.native_k)],
            NATIVE,
        );
        if let (Some(before), Some(after)) = (a.external_k, b.external_k) {
            for shift in [-1, 1] {
                c.line(
                    [x(a.at_ns), y(before) + shift],
                    [x(b.at_ns), y(after) + shift],
                    [182, 105, 43, 210],
                );
            }
        }
    }
    for point in p {
        if let Some(k) = point.external_k {
            c.disc([x(point.at_ns), y(k)], 2, EXTERNAL, true)
        }
    }
    if let Some(p) = index.and_then(|n| p.get(n)) {
        c.disc([x(p.at_ns), y(p.native_k)], 5, NATIVE, false);
        if let Some(k) = p.external_k {
            c.disc([x(p.at_ns), y(k)], 4, EXTERNAL, false)
        }
    }
    c.done()
}

fn cursor(w: &mut World, field: NodeIdx, t: &Trace) -> Option<usize> {
    let at = forms::text(w, field);
    if at.trim().is_empty() {
        return t.points.len().checked_sub(1);
    }
    let dt = at.trim().parse::<u64>().ok()?.checked_mul(1_000_000)?;
    let ns = t.settings.origin_ns.checked_add(dt)?;
    t.points.binary_search_by_key(&ns, |p| p.at_ns).ok()
}
fn sample(p: &Point) -> String {
    let external = p
        .external_k
        .map(|k| format!(" · external {k:.9} K · Δ {:+.9} K", k - p.native_k))
        .unwrap_or_default();
    let held = p
        .watts
        .map(|v| format!(" · holding {v:.9} W"))
        .unwrap_or_default();
    format!(
        "{} ns · native {:.9} K{external} · {:.9} J stored{held}",
        p.at_ns, p.native_k, p.dissipated_j
    )
}
pub(super) fn chart(w: &mut World, body: NodeIdx, trace: Signal<Option<Arc<Trace>>>) {
    let row = look::wrap_row(w, body);
    let field = forms::input(w, row, "Housing cursor ms", "", 110.);
    for (name, forward) in [("Previous exchange", false), ("Next exchange", true)] {
        look::button(w, row, name, move |w| {
            let Some(t) = w.get(trace) else { return };
            let at = cursor(w, field, &t).unwrap_or(0);
            let next = if forward {
                (at + 1).min(t.points.len() - 1)
            } else {
                at.saturating_sub(1)
            };
            let ms = (t.points[next].at_ns - t.settings.origin_ns) / 1_000_000;
            w.set_field_text(field, &ms.to_string());
        });
    }
    app::value(w, body, "Housing traces", move |w| {
        let Some(t) = w.get(trace) else {
            return Arc::from("Run the native housing or open a saved comparison");
        };
        let [lo, hi] = range(&t);
        let last = t.points.last().expect("checked nonempty series");
        let series = if last.external_k.is_some() {
            "Teal line · native   Orange dots · FMU"
        } else {
            "Teal line · native only"
        };
        let off = t
            .settings
            .switch_off_ms
            .map(|v| format!(" · switch at {v} ms"))
            .unwrap_or_default();
        Arc::from(format!(
            "{series} · time {} to {} ns{off} · {:.9} to {:.9} K · {} points\nFinal {}",
            t.settings.origin_ns,
            last.at_ns,
            lo,
            hi,
            t.points.len(),
            sample(last)
        ))
    });
    let image = w.image_from_bytes(Arc::<[u8]>::from(blank_png(SIZE)));
    let n = w.image(
        body,
        LayoutStyle::default().fixed(SIZE[0] as f32, SIZE[1] as f32),
        Visual::NONE,
        image,
        ImageFit::Fill,
    );
    w.semantics(
        n,
        lince_content::rows::Semantics {
            role: lince_content::rows::Role::Image,
            name: Some("Housing temperature over time".into()),
            ..Default::default()
        },
    );
    app::value(w, body, "Housing sample", move |w| {
        let Some(t) = w.get(trace) else {
            w.set_image_pixels(image, SIZE, Canvas::new(SIZE).done());
            return Arc::from("No trace selected");
        };
        let at = cursor(w, field, &t);
        w.set_image_pixels(image, SIZE, pixels(&t, at));
        match at {
            None => Arc::from("Choose an actual exchange time in milliseconds from the origin"),
            Some(i) => Arc::from(sample(&t.points[i])),
        }
    });
}
