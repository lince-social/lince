//! Place the canonical shop dimensions on a readable sheet. Preserve
//! each dimension as its original, independently readable exchange line.
//! The drawing reader regenerates the visible layer from the same data.
use serde::{Deserialize, Serialize};
use std::fmt::Write;

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub title: String,
    pub edges: Vec<[f64; 4]>,
    pub circles: Vec<[f64; 3]>,
    pub tags: Vec<([f64; 2], u32)>,
}
impl View {
    pub fn named(title: &str) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }
    pub fn outline(&mut self, points: &[[f64; 2]]) {
        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
            self.edges.push([a[0], a[1], b[0], b[1]]);
        }
    }
    pub fn rectangle(&mut self, x: f64, y: f64, u: f64, v: f64) {
        self.outline(&[[x, y], [u, y], [u, v], [x, v]])
    }
    fn project(&self, y: u32, out: &mut String) -> Result<(), String> {
        if self.title.len() > 256
            || self.title.chars().any(char::is_control)
            || self.edges.len() + self.circles.len() + self.tags.len() > 12000
        {
            return Err("A drawing view exceeds its geometry budget.".into());
        }
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        let mut include = |p: [f64; 2]| -> Result<(), String> {
            for i in 0..2 {
                if !p[i].is_finite() || p[i].abs() > 1e9 {
                    return Err("Drawing outside the millimetre range.".into());
                }
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i])
            }
            Ok(())
        };
        for &[x, y, u, v] in &self.edges {
            include([x, y])?;
            include([u, v])?;
        }
        for &[x, y, r] in &self.circles {
            if !(r > 0.) {
                return Err("Invalid circle radius.".into());
            }
            include([x - r, y - r])?;
            include([x + r, y + r])?;
        }
        for &(p, _) in &self.tags {
            include(p)?;
        }
        let scale = (842. / (hi[0] - lo[0])).min(210. / (hi[1] - lo[1]));
        if !(scale > 0. && scale.is_finite()) {
            return Err("Missing or degenerate view.".into());
        }
        let map = |x: f64, v: f64| {
            [
                480. + (x - 0.5 * (hi[0] + lo[0])) * scale,
                y as f64 + 151. - (v - 0.5 * (hi[1] + lo[1])) * scale,
            ]
        };
        writeln!(out,r##"<text x="32" y="{}" font-size="16" font-weight="bold">{}</text><g fill="none" stroke="#163650" stroke-width="1.5">"##,y+21,escape(&self.title)).ok();
        for &[x, y, u, v] in &self.edges {
            let [x, y] = map(x, y);
            let [u, v] = map(u, v);
            writeln!(out, r#"<path d="M{x:.3} {y:.3}L{u:.3} {v:.3}"/>"#).ok();
        }
        for &[x, y, r] in &self.circles {
            let [x, y] = map(x, y);
            writeln!(
                out,
                r#"<circle cx="{x:.3}" cy="{y:.3}" r="{:.3}"/>"#,
                scale * r
            )
            .ok();
        }
        out.push_str("</g>\n");
        for &([x, y], n) in &self.tags {
            let [x, y] = map(x, y);
            writeln!(out,r##"<text x="{x:.2}" y="{y:.2}" text-anchor="middle" fill="#974100" stroke="white" stroke-width="3" paint-order="stroke">#{n}</text>"##).ok();
        }
        Ok(())
    }
}
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn plain(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}
fn paragraph(out: &mut String, y: &mut u32, text: &str) {
    let mut current = String::new();
    let mut n = 0;
    for c in text.chars() {
        if c == '\n' || n >= 94 || (n >= 80 && c.is_whitespace()) {
            writeln!(
                out,
                r#"<text x="36" y="{}">{}</text>"#,
                *y,
                escape(&current)
            )
            .ok();
            *y += 20;
            current.clear();
            n = 0;
            if c.is_whitespace() {
                continue;
            }
        }
        current.push(c);
        n += 1;
    }
    writeln!(
        out,
        r#"<text x="36" y="{}">{}</text>"#,
        *y,
        escape(&current)
    )
    .ok();
    *y += 25;
}
const START: &str = "<metadata id=\"ailuros-source\"><![CDATA[\n";
const END: &str = "]]></metadata>\n";
const HEADER: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" data-layout=\"ailuros.sheet/1\" ";
pub fn compose(original: &str, views: &[View]) -> Result<String, String> {
    if original.contains("]]>")
        || !original.ends_with('\n')
        || original.len() > 4 << 20
        || views.len() > 128
    {
        return Err("Unsupported drawing data.".into());
    }
    let sheet = original
        .lines()
        .next()
        .and_then(|s| s.split_once("data-sheet=\""))
        .and_then(|(_, v)| v.strip_suffix("\">"))
        .ok_or("Missing sheet name.")?;
    let mut out = String::new();
    let mut y = 38u32;
    paragraph(
        &mut out,
        &mut y,
        &format!(
            "{}    /    DIMENSIONS IN mm    /    DO NOT SCALE",
            plain(sheet)
        ),
    );
    for view in views {
        view.project(y, &mut out)?;
        y += 282;
        if out.len() > 4 << 20 {
            return Err("Too much drawing geometry.".into());
        }
    }
    let mut number = 0;
    let mut note_number = 0;
    for line in original.lines() {
        if let Some(name) = line
            .strip_prefix("<g data-view=\"")
            .and_then(|s| s.strip_suffix("\">"))
        {
            y += 12;
            paragraph(&mut out, &mut y, &format!("VIEW    {}", plain(name)));
        } else if let Some((_, data)) = line.split_once("<metadata>") {
            let source = data
                .split_once("</metadata>")
                .ok_or("No dimension source.")?
                .0;
            let cols = source.split_whitespace().collect::<Vec<_>>();
            let [id, a, b, c, d, minus, plus] = cols.as_slice() else {
                return Err("Missing dimension.".into());
            };
            let [a, b, c, d] = [a, b, c, d].map(|v| v.parse::<f64>().unwrap_or(f64::NAN));
            let len = (c - a).hypot(d - b);
            if !len.is_finite() || len <= 0. {
                return Err("Invalid edge length.".into());
            }
            let (dx, dy) = ((c - a) / len * 53., (b - d) / len * 13.);
            number += 1;
            writeln!(out,r##"<path d="M{:.2} {:.2}L{:.2} {:.2}" stroke="#027069" stroke-width="2" stroke-linecap="round"/>"##,
                100.-dx,y as f64-dy,100.+dx,y as f64+dy).ok();
            writeln!(out,r#"<text x="184" y="{y}" font-weight="bold">{number}    {len:.6} mm    +{plus} / -{minus}</text>"#).ok();
            y += 20;
            paragraph(
                &mut out,
                &mut y,
                &format!("{id}    ({a}, {b}) to ({c}, {d})"),
            );
            y += 7;
        } else if let Some((_, rest)) = line
            .strip_prefix("<text data-note=\"")
            .and_then(|s| s.split_once("\">"))
        {
            let note = rest.strip_suffix("</text>").ok_or("Malformed note.")?;
            note_number += 1;
            paragraph(
                &mut out,
                &mut y,
                &format!("{note_number:02}   {}", plain(note)),
            );
        }
        if out.len() > 4 << 20 {
            return Err("Drawing text budget exceeded.".into());
        }
    }
    let model = serde_json::to_string(views)
        .map_err(|e| e.to_string())?
        .replace('>', "\\u003e");
    y += 28;
    let xml = format!(
        r##"{HEADER}width="960" height="{y}" viewBox="0 0 960 {y}">
{START}{model}
{original}{END}<rect width="960" height="{y}" fill="white"/>
<g font-family="monospace" font-size="14" fill="#142f40">
{out}</g>
</svg>
"##
    );
    if xml.len() > 4 << 20 {
        return Err("Split the sheet to stay within 4 MiB.".into());
    }
    Ok(xml)
}
/// Only accept an exact reconstruction. The embedded dimensions are
/// independently parsed by the release source handler as usual.
pub(crate) fn source(xml: &str) -> Result<&str, String> {
    if !xml.starts_with(HEADER) {
        return Ok(xml);
    }
    let data = xml
        .split_once(START)
        .and_then(|(_, d)| d.split_once(END))
        .ok_or("Missing drawing sources.")?
        .0;
    let (model, original) = data.split_once('\n').ok_or("Missing view geometry.")?;
    let views: Vec<View> = serde_json::from_str(model).map_err(|e| e.to_string())?;
    if compose(original, &views)? != xml {
        return Err("Visible drawing differs from its dimensions, views or notes.".into());
    }
    Ok(original)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sheet_checks_visible_geometry_and_notes() {
        let src = "<svg data-sheet=\"rib\">\n<text data-note=\"1\">steel</text>\n</svg>\n";
        let mut view = View::named("plan");
        view.rectangle(-40., -10., 40., 10.);
        let page = compose(src, &[view]).unwrap();
        assert_eq!(source(&page).unwrap(), src);
        assert!(source(&page.replace("stroke-width=\"1.5\"", "stroke-width=\"0\"")).is_err());
        assert!(source(&page.replacen(">steel<", ">aluminium<", 1)).is_err());
    }
}
