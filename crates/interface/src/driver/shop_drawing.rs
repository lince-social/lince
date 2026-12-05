use crate::{
    lab_form,
    store::{ComponentKinds, Entry},
};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "workspace.shop_drawing",
    name: "Manufacturing drawing",
    description: "Manufacturing drawing",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.shop_drawing.seeded",
    seed_ops: |_, _| vec![],
};
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != ENTRY.kind {
        return false;
    }
    lab_form::open(w, item, title, settings, pid, &FORM);
    true
}
const DEFAULT: &str = "plate-edge@1 10 10 70 90 0.2 0.3";
struct Dimension<'a> {
    feature: &'a str,
    endpoints: [f64; 4],
    length: f64,
    minus: f64,
    plus: f64,
}
fn dimension(source: &str) -> Result<Dimension<'_>, String> {
    let mut words = source.split_whitespace();
    let feature = words.next().ok_or("missing source feature")?;
    if !feature.contains('@')
        || !feature
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.@".contains(&b))
    {
        return Err("use feature-id@revision".into());
    }
    let values: Vec<f64> = words
        .map(|v| v.parse::<f64>().map_err(|_| "expected millimetres"))
        .collect::<Result<_, _>>()?;
    let &[x, y, u, v, minus, plus] = values.as_slice() else {
        return Err("expected four endpoint coordinates and two deviations".into());
    };
    let length = (u - x).hypot(v - y);
    if !values.iter().all(|n| n.is_finite() && n.abs() <= 1e8)
        || length <= 0.
        || minus < 0.
        || plus < 0.
        || minus > length
    {
        return Err("invalid edge or tolerance interval".into());
    }
    Ok(Dimension {
        feature,
        endpoints: [x, y, u, v],
        length,
        minus,
        plus,
    })
}
// Serialization accepts only the declared, canonical dimensioned-line SVG subset.
fn exchange(source: &str) -> Result<String, String> {
    let d = dimension(source)?;
    let [x, y, u, v] = d.endpoints;
    let w = (u - x).abs() + 12.;
    let h = (y - v).abs() + 12.;
    let left = x.min(u) - 6.;
    let top = y.min(v) - 6.;
    Ok(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="{left} {top} {w} {h}"><metadata>{source}</metadata><line id="edge" x1="{x}" y1="{y}" x2="{u}" y2="{v}" stroke="black"/><text x="{x}" y="{y}" font-size="3">{} mm +{} / -{}</text></svg>"#,
        d.length, d.plus, d.minus
    ))
}
fn reopen(svg: &str) -> Result<String, String> {
    let s = svg
        .split_once("<metadata>")
        .and_then(|(_, s)| s.split_once("</metadata>"))
        .ok_or("missing source metadata")?
        .0;
    if exchange(s)? != svg {
        return Err("drawing outside the supported canonical SVG subset".into());
    }
    Ok(s.into())
}
fn describe(s: &str) -> Result<String, String> {
    let d = dimension(s)?;
    Ok(format!(
        "Source edge {} · endpoints {:?} mm\nNominal {} mm · limits [{}, {}] mm\nExchange subset: one planar linear dimension in millimetres. Surface finish, GD&T and model topology are outside this drawing.",
        d.feature,
        d.endpoints,
        d.length,
        d.length - d.minus,
        d.length + d.plus
    ))
}
const FORM: (lab_form::Form, lab_form::FileExchange) = (
    lab_form::Form {
        initial: DEFAULT,
        fields: &[
            (
                "Feature@revision, endpoints x1 y1 x2 y2 and deviations − + (mm)",
                DEFAULT,
            ),
            ("SVG exchange", ""),
        ],
        actions: &["Accept geometry and tolerance", "Publish SVG", "Reopen SVG"],
        describe,
        edit: |old, a, v| {
            let s = match a {
                "Accept geometry and tolerance" => v[0].trim().to_owned(),
                "Reopen SVG" => reopen(v[1].trim())?,
                "Publish SVG" => return Ok((old.into(), exchange(old)?)),
                _ => return Err("unknown action".into()),
            };
            let report = describe(&s)?;
            Ok((s, report))
        },
    },
    lab_form::FileExchange {
        read: |s| reopen(s.trim()),
        write: exchange,
    },
);
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_and_limits_survive_exchange() {
        let svg = exchange(DEFAULT).unwrap();
        let source = reopen(&svg).unwrap();
        let d = dimension(&source).unwrap();
        assert_eq!(
            (d.feature, d.length, d.length - d.minus, d.length + d.plus),
            ("plate-edge@1", 100., 99.8, 100.3)
        );
        assert!(reopen(&svg.replace("100 mm", "99 mm")).is_err());
    }
}
