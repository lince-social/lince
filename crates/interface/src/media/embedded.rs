use super::model::Mesh;
use lince_content::{
    image::{ImageFit, ImageKey},
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    runs::RunState,
    style::{LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_media_components::{Request, request};
use lince_resources::Resource;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

pub const KIND: &str = "media.resource";
const INITIAL: [f32; 5] = [0.42, -0.18, 1., 0., 0.];

pub fn place(w: &mut World, json: &str) {
    let Ok(r) = serde_json::from_str::<Resource>(json) else {
        return w.notices.push("Invalid media reference".into());
    };
    if let Err(reason) = r.validate() {
        return w.notices.push(reason.into());
    }
    crate::store::add(
        w,
        vec![crate::adding::NewItem {
            placement: crate::adding::new_placement(
                lince_scene::Content::Native { kind: KIND.into() },
                [0., 0.],
                [600., 450.],
                if r.title.is_empty() {
                    "Media source"
                } else {
                    &r.title
                },
            ),
            settings: vec![(KIND.into(), lince_scene::Value::Text(json.into()))],
            area: None,
        }],
    );
}

struct Viewer {
    model: RefCell<Option<Arc<Mesh>>>,
    view: Cell<[f32; 5]>,
    drawing: Cell<bool>,
    image: Signal<Option<ImageKey>>,
    status: Signal<Arc<str>>,
}

impl Viewer {
    fn draw(self: &Rc<Self>, w: &mut World) {
        let Some(model) = self.model.borrow().clone() else {
            return;
        };
        if self.drawing.replace(true) {
            return;
        }
        let view = self.view.get();
        let this = self.clone();
        w.job(
            move || model.render(view),
            move |w, result| {
                this.drawing.set(false);
                if !w.rt.signal_alive(this.image.id) {
                    return;
                }
                if view != this.view.get() {
                    this.draw(w);
                    return;
                }
                match result {
                    Ok(bytes) => {
                        let key = w.image_from_bytes(bytes);
                        w.set(this.image, Some(key));
                        w.set(this.status, "".into());
                    }
                    Err(reason) => w.set(this.status, reason.into()),
                }
            },
        );
    }
    fn adjust(self: &Rc<Self>, w: &mut World, i: usize, delta: f32) {
        let mut view = self.view.get();
        if i == 5 {
            view = INITIAL;
        } else {
            view[i] += delta;
            view[1] = view[1].clamp(-1.56, 1.56);
            view[2] = view[2].clamp(0.1, 5.);
        }
        self.view.set(view);
        self.draw(w);
    }
}

pub fn show(w: &mut World, parent: NodeIdx, json: &str) {
    let Ok(r) = serde_json::from_str::<Resource>(json) else {
        return;
    };
    if r.validate().is_err() {
        return;
    }
    let item: ItemId = w.rows.item[parent as usize];
    let root = look::column(w, parent, 4.);
    let controls = w.signal(false);
    let toggler = look::toggle(
        w,
        root,
        move |w| {
            if w.get(controls) {
                "Hide media controls"
            } else {
                "Show media controls"
            }
            .into()
        },
        move |w| {
            let open = w.get(controls);
            w.set(controls, !open);
        },
    );
    look::on_key(w, toggler, move |w, _, key, _| match key {
        0xffc7 | 0xff67 => {
            w.set(controls, true);
            true
        }
        0xff1b => {
            w.set(controls, false);
            true
        }
        _ => false,
    });
    let details = look::column(w, root, 3.);
    let r = Arc::new(r);
    let metadata = r.clone();
    look::keyed(
        w,
        details,
        move |w| w.get(controls).then_some(()).into_iter().collect(),
        move |w, p, _| {
            let col = look::column(w, p, 2.);
            for value in [
                &metadata.title,
                &metadata.attribution,
                &metadata.license,
                &metadata.uri,
            ] {
                if !value.is_empty() {
                    look::paragraph(w, col, look::SMALL, look::MUTED, value);
                }
            }
            col
        },
    );
    if r.media_type.starts_with("video/")
        || r.media_type.starts_with("audio/")
        || r.media_type == "image/gif"
    {
        lince_media_components::video::Panel::resource(
            w,
            item,
            root,
            json,
            r.locator.start_ms.unwrap_or(0),
        );
        return;
    }
    if !r.media_type.starts_with("image/")
        && !matches!(
            r.media_type.as_str(),
            "model/gltf-binary" | "model/gltf+json"
        )
    {
        if let Some(preview) = w.ext::<lince_component_hosts::SourcePreview>() {
            (preview.0)(w, root, json);
        }
        return;
    }
    let image = w.signal(None);
    let status = w.signal(Arc::<str>::from(""));
    let run = w.signal(None);
    let viewer = Rc::new(Viewer {
        model: Default::default(),
        view: Cell::new(INITIAL),
        drawing: Cell::new(false),
        image,
        status,
    });
    let request_preview = {
        let resource = json.to_owned();
        let viewer = viewer.clone();
        Rc::new(move |w: &mut World, download| {
            if let Some(id) = w.get(run) {
                w.forget_run(id);
            }
            let id = request(
                w,
                item,
                Request::Resource {
                    json: resource.clone(),
                    download,
                },
            );
            w.set(run, Some(id));
            w.set(status, "Loading resource…".into());
            let viewer = viewer.clone();
            w.on_run_end(id, move |w, end| {
                if w.peek(run) != Some(Some(id)) {
                    return;
                }
                w.set(run, None);
                match end {
                    RunState::Done(Some(answer)) => {
                        if let Some(bytes) = answer.get::<Arc<[u8]>>() {
                            let key = w.image_from_bytes(bytes.clone());
                            w.set(image, Some(key));
                            w.set(status, "".into());
                        } else if let Some(model) = answer.get::<Arc<Mesh>>() {
                            viewer.model.replace(Some(model.clone()));
                            viewer.draw(w);
                        }
                    }
                    RunState::Failed(why) => w.set(status, why.clone()),
                    _ => {}
                }
                w.forget_run(id);
            });
        })
    };
    let inspect = request_preview.clone();
    let resource = json.to_owned();
    lince_media_components::mounted::register(w, item, "resource", move |w, op:&Request, apply| {
        let Request::Resource {json,download} = op else { return Err("Choose a resource request".into()) };
        if *json != resource { return Err("Resource selection changed".into()); }
        let current = w.peek(run).ok_or("Resource viewer closed")?;
        if apply { inspect(w,*download); }
        Ok(serde_json::json!(current))
    });
    request_preview(w, false);
    let download = look::button(w, root, "Download and open resource", move |w| {
        request_preview(w, true)
    });
    w.part_key(download, "geist-authority");
    look::status(w, root, "Resource status", move |w| w.get(status));
    let host = look::column(w, root, 0.);
    look::keyed(
        w,
        host,
        move |w| w.get(image).into_iter().collect(),
        |w, parent, key| {
            w.image(
                parent,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fixed(224.)),
                Visual::NONE,
                *key,
                ImageFit::Contain,
            )
        },
    );
    if r.media_type.starts_with("model/") {
        let row = look::row(w, root, 3.);
        for (label, axis, amount) in [
            ("Orbit left", 0, -0.2),
            ("Orbit right", 0, 0.2),
            ("Tilt up", 1, 0.15),
            ("Tilt down", 1, -0.15),
            ("Zoom in", 2, 0.2),
            ("Zoom out", 2, -0.2),
            ("Reset", 5, 0.),
        ] {
            let v = viewer.clone();
            look::button(w, row, label, move |w| v.adjust(w, axis, amount));
        }
        let row = look::row(w, root, 3.);
        for (label, axis, amount) in [
            ("Pan left", 3, -16.),
            ("Pan right", 3, 16.),
            ("Pan up", 4, -16.),
            ("Pan down", 4, 16.),
        ] {
            let v = viewer.clone();
            look::button(w, row, label, move |w| v.adjust(w, axis, amount));
        }
    }
    w.on_cleanup(move |w| {
        if let Some(id) = w.peek(run).flatten() {
            w.forget_run(id);
        }
    });
}
