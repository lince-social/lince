use super::*;
use lince_content::style::Dir;

fn resident(w: &mut W, elem: Node, style: &str) {
    use lince_components::lynx::{Lynx, Mode, Painter, Posture, Rules};
    use lince_content::image::ImageFit;

    let mut cat = Lynx::new(
        Rules { mode: Mode::Static, pose: Posture::Sit, ..Default::default() },
        1,
    ).unwrap();
    cat.set_style(style);
    let size = [144, 144];
    let key = w.image_canvas(size);
    w.image(
        elem,
        LayoutStyle::default().w(Sizing::Fill(1.)).h(Sizing::Fill(1.)),
        Visual::NONE,
        key,
        ImageFit::Contain,
    );
    w.effect(move |w| {
        let mut pixels = vec![0; 144 * 144 * 4];
        let mut painter = Painter::default();
        painter.palette = lince_components::look::lynx_palette(w, None);
        painter.draw(cat.view(), 144, &mut pixels);
        w.set_image_pixels(key, size, pixels.into());
    });
}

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

fn colour(value: &Value) -> Option<u32> {
    let text = value.as_str()?.strip_prefix('#')?;
    if text.len() != 6 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(text, 16).ok()?.to_be_bytes();
    Some(lince_content::style::rgba(r, g, b, 255))
}

fn text_ink(fill: Option<u32>) -> u32 {
    let Some(fill) = fill else { return look::INK };
    let [r, g, b, _] = fill.to_le_bytes();
    if 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) >= 128_000 {
        lince_content::style::rgba(0, 0, 0, 255)
    } else {
        lince_content::style::rgba(255, 255, 255, 255)
    }
}

const VIEW: [f32; 2] = [680., 480.];

fn pin(pin: &Value, size: [f32; 2]) -> Option<[f32; 4]> {
    let p: nucleus::canvas::Pinned = serde_json::from_value(pin.clone()).ok()?;
    let [width, height] = size.map(|n| n * p.scale as f32);
    let x = p.anchor[0] as f32 * (VIEW[0] - width) + p.offset[0] as f32;
    let y = p.anchor[1] as f32 * (VIEW[1] - height) + p.offset[1] as f32;
    let rect = [x, y, width, height];
    (width > 0. && height > 0. && rect.iter().all(|n| n.is_finite())).then_some(rect)
}

pub(super) fn draw(w: &mut W, root: Node, layout: &Value, change: Node, selection: Node) {
    draw_near(w,root,layout,change,selection,None)
}

pub(super) fn draw_near(w:&mut W,root:Node,layout:&Value,change:Node,selection:Node,arrival:Option<[f32;3]>){
    let elements = rows(layout, "elements");
    let style = |e: &Value| &layout["presentation"][string(e, "id")];
    let pinned = |e: &Value| !style(e)["pinned"].is_null();
    let rects = elements.iter().filter(|e| !pinned(e)).filter_map(bounds);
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
    if elements.is_empty() {
        note(w, root, "No permitted elements");
        return;
    }
    if let Some([x,y,radius])=arrival{
        let r=radius.clamp(1.,5000.);
        let extent=r*VIEW[1]/VIEW[0];
        left=x-r;
        right=x+r;
        top=y-extent;
        bottom=y+extent;
    }
    let scale = (VIEW[0] / (right - left).max(1.))
        .min(VIEW[1] / (bottom - top).max(1.))
        .min(1.);
    let viewport = if elements.iter().any(pinned) {
        VIEW
    } else {
        [(right - left) * scale, (bottom - top) * scale]
    };
    if viewport.iter().any(|n| !n.is_finite() || *n <= 0.) {
        return;
    }
    let surface = w.node(
        root,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
                .fixed(viewport[0], viewport[1])
                .clip()
        },
        Visual::NONE,
    );
    let mut groups = std::collections::BTreeMap::<String, Vec<String>>::new();
    for e in elements
        .iter()
        .filter(|e| !pinned(e))
        .chain(elements.iter().filter(|e| pinned(e)))
    {
        let Some([x, y, width, height]) = bounds(e) else {
            continue;
        };
        let style = style(e);
        let [x, y, width, height] = if pinned(e) {
            let Some(rect) = pin(&style["pinned"], [width, height]) else {
                continue;
            };
            rect
        } else {
            [
                (x - left) * scale,
                (y - top) * scale,
                width * scale,
                height * scale,
            ]
        };
        if arrival.is_some() && (x>=viewport[0] || y>=viewport[1] || x+width<0. || y+height<0.){continue}
        let body = &e["component"]["state"];
        let is_text = string(body, "kind") == "text";
        let fill = colour(&style["tokens"]["SandBackground"]).filter(|_| is_text);
        let border = colour(&style["tokens"]["SandBorder"]).filter(|_| is_text);
        let id = string(e, "id").to_owned();
        let group = style["group"].as_str();
        if let Some(group) = group {
            groups.entry(group.into()).or_default().push(id.clone());
        }
        let elem = w.node(
            surface,
            NodeKind::Box,
            LayoutStyle {
                free_pos: [x, y],
                ..LayoutStyle::column().fixed(width, height).pad(3.).clip()
            },
            Visual {
                fill: fill.unwrap_or(look::BORDER),
                border_colour: border.unwrap_or(look::ACCENT),
                border: if group.is_some() || border.is_some() {
                    2.
                } else {
                    0.
                },
                ..Visual::NONE
            },
        );
        let item = id.clone();
        let disabled = rows(layout, "disabled_controls").iter().any(|v| v == &id);
        match string(body, "kind") {
            _ if e["component"]["source"]=="native" && e["component"]["kind"]=="lynx" => {
                resident(w,elem,string(&e["component"]["settings"],"lynx.style"));
            }
            "text" => {
                look::paragraph(w, elem, look::SMALL, text_ink(fill), string(body, "text"));
            }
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
                if rows(layout, "disabled_areas").iter().any(|v| v == &id) {
                    note(w, elem, "Suspended");
                } else if let Some(rules) = layout["areas"].get(&id) {
                    info(w, elem, rules);
                }
            }
            _ if disabled => note(w, elem, "Control suspended"),
            _ => info(w, elem, &e["component"]),
        }
        let label = if pinned(e) {
            format!("Pinned {item}")
        } else {
            item.clone()
        };
        button(w, elem, &label, move |w| w.set_field_text(selection, &item));
    }
    for (group, ids) in groups {
        note(
            w,
            root,
            &format!("Group {group} includes {}", ids.join(", ")),
        );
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
    fn note_pins_respect_screen_anchors_offsets_scale_and_static_colour() {
        let value = json!({"anchor":[1,0],"offset":[-15,22],"scale":0.5});
        assert_eq!(pin(&value, [200., 80.]), Some([565., 22., 100., 40.]));
        assert_eq!(
            colour(&json!("#104ffe")),
            Some(lince_content::style::rgba(16, 79, 254, 255))
        );
        assert_eq!(colour(&json!("#104ffe00")), None);
        assert_eq!(colour(&json!({"record":"private"})), None);
        assert_ne!(
            text_ink(colour(&json!("#111111"))),
            text_ink(colour(&json!("#eeeeee")))
        );
    }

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
