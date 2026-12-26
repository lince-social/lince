use super::*;
use lince_content::style::Dir;

fn bounds(value: &Value) -> Option<[f32; 4]> {
    let v = &value["geometry"];
    let number = |k: &str, i: usize| v[k][i].as_f64().filter(|n| n.is_finite()).map(|n| n as f32);
    let width = number("size", 0)?;
    let height = number("size", 1)?;
    if width <= 0. || height <= 0. {
        return None;
    }
    let rect = [
        number("position", 0)? - width * 0.5,
        number("position", 1)? - height * 0.5,
        width,
        height,
    ];
    rect.iter().all(|n| n.is_finite()).then_some(rect)
}

pub(super) fn draw(w: &mut W, root: Node, layout: &Value, change: Node, selection: Node) {
    let elements = rows(layout, "elements");
    let rects = elements.iter().filter_map(bounds);
    let [mut left, mut top, mut right, mut bottom] = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for [x, y, width, height] in rects {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + width);
        bottom = bottom.max(y + height);
    }
    if !right.is_finite() {
        note(w, root, "No permitted elements");
        return;
    }
    let scale = (680. / (right - left).max(1.))
        .min(480. / (bottom - top).max(1.))
        .min(1.);
    let surface = w.node(
        root,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
                .fixed((right - left) * scale, (bottom - top) * scale)
                .clip()
        },
        Visual::NONE,
    );
    for e in elements {
        let Some([x, y, width, height]) = bounds(e) else {
            continue;
        };
        let elem = w.node(
            surface,
            NodeKind::Box,
            LayoutStyle {
                free_pos: [(x - left) * scale, (y - top) * scale],
                ..LayoutStyle::column()
                    .fixed(width * scale, height * scale)
                    .pad(3.)
                    .clip()
            },
            Visual {
                fill: look::BORDER,
                ..Visual::NONE
            },
        );
        let id = string(e, "id").to_owned();
        let item = id.clone();
        button(w, elem, &id, move |w| w.set_field_text(selection, &item));
        let body = &e["component"]["state"];
        let disabled = rows(layout, "disabled_controls").iter().any(|v| v == &id);
        match string(body, "kind") {
            "text" => note(w, elem, string(body, "text")),
            "record" => note(w, elem, string(body, "record")),
            "button" if !disabled => {
                let action = body["action"].clone();
                button(w, elem, string(body, "label"), move |w| {
                    let command = json!({"operation":"invoke","element":id,"path":[],"event":null,"action":action});
                    w.set_field_text(change, &pretty(&command));
                });
            }
            "area" => {
                title(w, elem, "Area");
                if let Some(rules) = layout["areas"].get(&id) {
                    info(w, elem, rules);
                }
            }
            _ => info(w, elem, &e["component"]),
        }
    }
}

pub(super) fn editor(
    w: &mut W,
    root: Node,
    placement: Node,
    change: Node,
    status: Signal<Arc<str>>,
) {
    let editing = toggle(w, root, "Edit a hosted Record", false);
    w.effect(move|w|{
        if !w.get(editing){return;}
        let record=field(w,root,"Hosted Record","",128);
        let value_field=field(w,root,"New value","",8192);
        let predicate=field(w,root,"Predicate or extension namespace","",128);
        let object=field(w,root,"Assertion object","",128);
        let assertion=field(w,root,"Assertion UID","",128);
        let quantity=field(w,root,"Exact quantity","",128);
        let unit=field(w,root,"Unit","",128);
        for kind in ["head","body","slug","unit","extension","assert","retract","assertion_value","refine","identity","delete_record","restore_record"]{
            button(w,root,&format!("Prepare {}",kind.replace('_'," ")),move|w|{
                let get=|n|{let s=value(w,n);(!s.is_empty()).then_some(s)};
                let uid=value(w,record);let data=value(w,value_field);let p=value(w,predicate);
                let edit=match kind{
                    "head"=>json!({"operation":"text","head":data}),"body"=>json!({"operation":"text","body":data}),
                    "slug"=>json!({"operation":"slug","slug":get(value_field)}),"unit"=>json!({"operation":"unit","unit":get(unit)}),
                    "extension"=>match serde_json::from_str::<Value>(&data){Ok(v)=>json!({"operation":kind,"namespace":p,"value":v}),Err(e)=>{w.set(status,e.to_string().into());return;}},
                    "assert"=>json!({"operation":kind,"predicate":p,"object":get(object),"quantity":get(quantity),"unit":get(unit)}),
                    "retract"=>json!({"operation":kind,"assertion":value(w,assertion)}),
                    "assertion_value"=>json!({"operation":kind,"assertion":value(w,assertion),"quantity":get(quantity),"unit":get(unit)}),
                    "refine"=>json!({"operation":kind,"predicate":p,"object":value(w,object)}),
                    "identity"=>json!({"operation":kind,"predicate":get(predicate)}),
                    "delete_record"=>{w.set_field_text(change,&pretty(&json!({"operation":kind,"record":uid})));return;},
                    _=>{let target=value(w,placement);w.set_field_text(change,&pretty(&json!({"operation":kind,"record":uid,"slug":get(value_field),"placement":target,"geometry":{"position":[0,0],"size":[240,160]}})));return;}
                };
                w.set_field_text(change,&pretty(&json!({"operation":"edit_record","record":uid,"edits":[edit]})));
            });
        }
    });
}

#[cfg(test)]
mod geometry_tests {
    use super::*;

    #[test]
    fn unequal_items_share_the_same_center_as_host_area_checks() {
        for size in [[240., 120.], [50., 30.]] {
            let element = json!({"geometry":{"position":[10,-45],"size":size}});
            let [x, y, width, height] = bounds(&element).unwrap();
            assert_eq!([x + width / 2., y + height / 2.], [10., -45.]);
        }
        assert!(bounds(&json!({"geometry":{"position":[0,0],"size":[0,2]}})).is_none());
    }
}
