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
    lab_form::open(w, item, title, settings, pid, &PressForm);
    true
}
const DEFAULT: &str = "plate-edge@1 10 10 70 90 0.2 0.3";
/// One planar linear dimension: its source feature, its edge, its length and its deviations, mm.
pub(crate) struct Dimension<'a> {
    pub(crate) feature: &'a str,
    pub(crate) endpoints: [f64; 4],
    pub(crate) length: f64,
    pub(crate) minus: f64,
    pub(crate) plus: f64,
}
/// Read `feature@revision x1 y1 x2 y2 minus plus`, refusing anything else.
pub(crate) fn dimension(source: &str) -> Result<Dimension<'_>, String> {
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
pub(crate) fn exchange(source: &str) -> Result<String, String> {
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
/// A dimension as a builder reads it.
pub(crate) fn describe(s: &str) -> Result<String, String> {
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
        // The accepted edge is the document; the SVG exchange field starts empty.
        fields_of: |d| vec![Some(d.to_owned()), Some(String::new())],
    },
    lab_form::FileExchange {
        read: |s| reopen(s.trim()),
        write: exchange,
    },
);
struct PressForm;
impl lab_form::FormSource for PressForm {
    fn parts(&self) -> (&lab_form::Form, Option<lab_form::FileExchange>) {
        (&FORM.0, Some(FORM.1))
    }
    fn extra(
        &self,
        w: &mut World,
        body: lince_content::rows::NodeIdx,
        doc: std::rc::Rc<std::cell::RefCell<String>>,
        status: lince_content::reactive::Signal<std::sync::Arc<str>>,
        saved: lab_form::StudyReport,
    ) {
        use lince_controls::look;
        type Press = lince_laboratory::coupon_press::Method;
        // A reopened drawing shows the inputs its saved study ran on: the specimen's
        // "thickness width length shortening hold | prior" without the edge's length.
        let kept =
            super::linked_study::saved_inputs::<Press>(&saved, &doc.borrow()).and_then(|inputs| {
                let words: Vec<&str> = inputs.split_whitespace().collect();
                let &[thickness, width, _, shortening, hold, "|", prior] = words.as_slice() else {
                    return None;
                };
                Some(format!("{thickness} {width} {shortening} {hold} {prior}"))
            });
        let params = look::input(
            w,
            body,
            Default::default(),
            "Thickness mm, width mm, shortening, hold s, prior viscous strain",
            kept.as_deref().unwrap_or("10 20 0.05 1 0"),
            120,
        );
        super::linked_study::buttons::<lince_laboratory::coupon_press::Method>(
            w,
            body,
            "Press coupon along accepted edge",
            doc,
            status,
            saved,
            move |w, document| {
                let edge = dimension(document)?;
                let v = look::field_text(w, params);
                let words: Vec<_> = v.split_whitespace().collect();
                let &[thickness, width, shortening, hold, prior] = words.as_slice() else {
                    return Err(
                        "Enter thickness, width, shortening, hold and initial viscous strain"
                            .into(),
                    );
                };
                Ok((
                    lince_laboratory::scalar_study::Specimen {
                        source: format!("drawing/{}", edge.feature),
                        parameters: format!(
                            "{thickness} {width} {} {shortening} {hold} | {prior}",
                            edge.length
                        ),
                        resolution: 32,
                    },
                    format!(
                        "Accepted drawing edge {} · endpoints {:?} mm",
                        edge.feature, edge.endpoints
                    ),
                ))
            },
        );
    }
}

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
