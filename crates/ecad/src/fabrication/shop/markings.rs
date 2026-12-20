//! Single-stroke workshop lettering. A polyline uses a 5 × 7 grid,
//! each pair of digits is x,y and a space lifts the pen.
use super::*;
use crate::kicad::board::Placement;

fn glyph(c: char) -> Option<&'static str> {
    Some(match c {
        '0' => "103041453616050110 0541",
        '1' => "022026 0646",
        '2' => "0110304142230646",
        '3' => "0040233344453606",
        '4' => "3036 300444",
        '5' => "4000033344453606",
        '6' => "40100105163645443303",
        '7' => "004016",
        '8' => "100102133342413010 1304051636454433",
        '9' => "463641301001021343",
        'A' => "060110304146 0343",
        'B' => "06003041423303 3344453606",
        'C' => "4130100105163645",
        'D' => "06002041452606",
        'E' => "40000646 0333",
        'F' => "060040 0333",
        'G' => "41301001051636454323",
        'H' => "0006 4046 0343",
        'I' => "0040 2026 0646",
        'J' => "104045361605",
        'K' => "0006 400346",
        'L' => "000646",
        'M' => "0600234046",
        'N' => "06004640",
        'O' => "103041453616050110",
        'P' => "06003041423303",
        'Q' => "103041453616050110 2446",
        'R' => "06003041423303 2346",
        'S' => "413010010213334445361605",
        'T' => "0040 2026",
        'U' => "000516364540",
        'V' => "002640",
        'W' => "0016243640",
        'X' => "0046 4006",
        'Y' => "002340 2326",
        'Z' => "00400646",
        '-' => "0343",
        '_' => "0646",
        '.' => "2526",
        '+' => "0343 2125",
        '/' => "0640",
        '\\' => "0046",
        ' ' => "",
        ':' => "2122 2425",
        '=' => "0242 0444",
        '!' => "2024 2526",
        '(' => "30111536",
        ')' => "10313516",
        '<' => "400346",
        '>' => "004306",
        _ => return None,
    })
}
fn point(n: &Node, key: &str) -> Result<Point> {
    let v = n.child(key).ok_or_else(|| format!("missing {key}"))?;
    Ok([
        kicad::mm_to_nm(v.text(1).ok_or("missing x")?, key)?,
        kicad::mm_to_nm(v.text(2).ok_or("missing y")?, key)?,
    ])
}
fn translate([x, y]: Point, [dx, dy]: Point) -> Point {
    [x + dx, y + dy]
}
fn has(n: &Node, key: &str) -> bool {
    (1..n.items().len()).any(|i| n.text(i) == Some(key))
}
fn mark(n: &Node, owner: Option<&Placement>) -> Result<Mark> {
    let place = |p| up(owner.map_or(p, |fp| translate(fp.at, kicad::rotate(p, fp.rotation_mdeg))));
    let mut lines = vec![];
    let mut text = None;
    match n.head().unwrap_or("") {
        "gr_line" | "fp_line" | "gr_rect" | "fp_rect" => {
            let desc = n.child("stroke").unwrap_or(n);
            if !matches!(val(desc, "type"), None | Some("default" | "solid"))
                || !matches!(val(n, "fill"), None | Some("no" | "none"))
            {
                return Err("unsupported fill or line style".into());
            }
            let width = length(desc, "width")?
                .filter(|w| *w > 0)
                .ok_or("missing stroke width")?;
            let a = point(n, "start")?;
            let b = point(n, "end")?;
            let path = if n.head().is_some_and(|h| h.ends_with("_rect")) {
                vec![a, [b[0], a[1]], b, [a[0], b[1]], a]
            } else {
                vec![a, b]
            };
            for pair in path.windows(2) {
                lines.push(Stroke {
                    from: place(pair[0]),
                    to: place(pair[1]),
                    width,
                })
            }
        }
        "gr_text" | "fp_text" | "property" => {
            let value = n
                .text(if n.head() == Some("gr_text") { 1 } else { 2 })
                .ok_or("missing legend")?;
            let value = if matches!(value, "%R" | "\u{24}{REFERENCE}") {
                owner
                    .and_then(|fp| fp.reference())
                    .ok_or("no reference to mark")?
            } else {
                value
            };
            if value.len() > 80 || value.trim().is_empty() {
                return Err("legend must be 1–80 visible characters".into());
            }
            let at = place(point(n, "at")?);
            let angle = kicad::deg_to_mdeg(
                n.child("at").and_then(|v| v.text(3)).unwrap_or("0"),
                "text orientation",
            )?
            .rem_euclid(360000);
            let effects = n.child("effects").ok_or("missing letter size")?;
            let font = effects.child("font").ok_or("missing font")?;
            if ["face", "bold", "italic"]
                .iter()
                .any(|k| has(font, k) || font.child(k).is_some_and(|f| f.text(1) != Some("no")))
            {
                return Err("the lettering profile uses plain single strokes".into());
            }
            let [h, w] = point(font, "size")?;
            let width = length(font, "thickness")?.unwrap_or(h / 7);
            if !(1..=20_000_000).contains(&w)
                || !(1..=20_000_000).contains(&h)
                || width <= 0
                || width > w.min(h) / 3
            {
                return Err("letter or stroke size outside the marking profile".into());
            }
            let just = |key| effects.child("justify").is_some_and(|j| has(j, key));
            let mirror = if just("mirror") { -1 } else { 1 };
            let advance = w + 2 * width;
            let span = advance * value.chars().count() as i64 - 2 * width;
            let left = if just("left") {
                0
            } else if just("right") {
                -span
            } else {
                -span / 2
            };
            let top = if just("top") {
                0
            } else if just("bottom") {
                -h
            } else {
                -h / 2
            };
            for (i, c) in value.chars().enumerate() {
                let paths =
                    glyph(c).ok_or_else(|| format!("letter {c:?} not in the marking alphabet"))?;
                for path in paths.split_whitespace() {
                    let points = path
                        .as_bytes()
                        .chunks_exact(2)
                        .map(|xy| {
                            let x = left + i as i64 * advance + w * i64::from(xy[0] - b'0') / 4;
                            let y = top + h * i64::from(xy[1] - b'0') / 6;
                            translate(at, up(kicad::rotate([mirror * x, y], angle)))
                        })
                        .collect::<Vec<_>>();
                    for pair in points.windows(2) {
                        lines.push(Stroke {
                            from: pair[0],
                            to: pair[1],
                            width,
                        })
                    }
                }
            }
            text = Some(value.to_string())
        }
        other => return Err(format!("unsupported {other} on the marking layer")),
    }
    Ok(Mark { text, lines })
}

pub(super) fn read(node: &Node, owner: Option<&Placement>, art: &mut Artwork) -> Result<()> {
    for (index, n) in node.items().iter().enumerate() {
        let Some(layer) = val(n, "layer") else {
            continue;
        };
        if has(n, "hide") || n.child("hide").is_some_and(|h| h.text(1) != Some("no")) {
            continue;
        }
        let source = format!(
            "{} · {} {} · {layer}",
            owner.map(|p| p.uuid.as_str()).unwrap_or("board"),
            n.head().unwrap_or("item"),
            val(n, "uuid")
                .map(str::to_owned)
                .unwrap_or_else(|| format!("#{index}"))
        );
        if matches!(layer, "F.Paste" | "B.Paste" | "F.Mask" | "B.Mask") {
            return Err(format!(
                "{source} · free artwork on a pad process layer is unsupported"
            ));
        }
        if layer.ends_with(".Cu")
            && n.head()
                .is_some_and(|h| h.starts_with("gr_") || h.starts_with("fp_") || h == "property")
        {
            return Err(format!("{source} · copper graphics are unsupported"));
        }
        if !matches!(
            layer,
            "F.SilkS" | "B.SilkS" | "F.Silkscreen" | "B.Silkscreen"
        ) {
            continue;
        }
        let m = mark(n, owner).map_err(|why| format!("{source} · {why}"))?;
        art.marks.entry(layer.into()).or_default().push(m);
    }
    Ok(())
}
