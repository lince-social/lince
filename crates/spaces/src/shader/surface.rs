//! A Sand's surface and the presentation of Records in one Castle.
use super::catalog::field;
use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub organ: String,
    pub source: String,
    pub record: String,
    pub effect_id: String,
    pub quantity_only: bool,
    pub quantity: String,
    pub size: f32,
    pub gap: f32,
    pub elevation: f32,
    pub billboard: bool,
    pub sphere: bool,
    pub motion: bool,
    pub frozen: bool,
    pub enabled: bool,
    pub distance: String,
    pub min_pixels: f32,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            organ: String::new(),
            source: String::new(),
            record: String::new(),
            effect_id: String::new(),
            quantity: String::new(),
            quantity_only: false,
            size: 120.,
            gap: 16.,
            elevation: 40.,
            billboard: false,
            sphere: false,
            motion: true,
            frozen: false,
            enabled: true,
            distance: "thumbnail".into(),
            min_pixels: 32.,
        }
    }
}
impl Appearance {
    pub fn valid(&self) -> bool {
        self.organ.len() <= 256
            && self.source.len() <= MAX_SOURCE
            && self.record.len() <= 256
            && self.quantity.len() <= 128
            && self.effect_id.len() <= 64
            && self
                .effect_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && (32.0..=256.0).contains(&self.size)
            && (0.0..=64.0).contains(&self.gap)
            && (0.0..=256.0).contains(&self.elevation)
            && (8.0..=128.0).contains(&self.min_pixels)
            && matches!(self.distance.as_str(), "thumbnail" | "hide" | "live")
    }
}

type Submit = dyn Fn(&mut World, Option<Appearance>) -> Result<(), String>;
pub fn editor(
    title: String,
    start: Appearance,
    record_override: bool,
    submit: Rc<Submit>,
) -> Builder {
    let fields = Rc::new(RefCell::new([
        start.record.clone(),
        start.organ.clone(),
        start.effect_id.clone(),
        start.quantity.clone(),
        start.size.to_string(),
        start.gap.to_string(),
        start.elevation.to_string(),
        start.min_pixels.to_string(),
    ]));
    let draft = Rc::new(RefCell::new(start));
    let doc = Doc::new(&draft.borrow().source, Syntax::Rust, 4);
    Rc::new(move |w, item, root| {
        let page = w.node(
            root,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .scroll_y()
                .pad(8.)
                .gap(5.),
            Visual::NONE,
        );
        look::label(w, page, look::TITLE, look::INK, &title);
        let status = w.signal(Arc::<str>::from(""));
        let d = draft.borrow();
        let values = fields.borrow();
        let row = crate::parts::row(w, page);
        let reference = field(w, row, "Record UID for the surface", &values[0], 256);
        let organ = field(
            w,
            row,
            "Source Organ UID (blank for this Cell)",
            &values[1],
            256,
        );
        let effect = field(w, row, "Effect ID (empty for default)", &values[2], 64);
        let qty = field(w, row, "Preview quantity", &values[3], 128);
        let row = crate::parts::row(w, page);
        let size = field(w, row, "Size", &values[4], 8);
        let gap = field(w, row, "Gap", &values[5], 8);
        let elevation = field(w, row, "Elevation", &values[6], 8);
        let pixels = field(w, row, "Distance threshold (pixels)", &values[7], 8);
        let row = crate::parts::row(w, page);
        drop(values);
        for (index, node) in [reference, organ, effect, qty, size, gap, elevation, pixels]
            .into_iter()
            .enumerate()
        {
            let fields = fields.clone();
            w.effect(move |w| {
                if let Some((value, _)) = w.field_value(node) {
                    fields.borrow_mut()[index] = value.to_string();
                }
            });
        }
        for (name, get) in [
            ("Effect enabled", (0, d.enabled)),
            ("Billboard", (1, d.billboard)),
            ("Record sphere", (2, d.sphere)),
            ("Motion", (3, d.motion)),
            ("Freeze snapshot", (4, d.frozen)),
            (
                "Use local WGSL with the Record quantity",
                (5, d.quantity_only),
            ),
        ] {
            let state = w.signal(get.1);
            let d = draft.clone();
            let group = crate::parts::row(w, row);
            w.effect(move |w| {
                let value = w.get(state);
                let d = d.clone();
                crate::parts::castle_button(
                    w,
                    group,
                    &format!("{name} · {}", if value { "on" } else { "off" }),
                    move |w| {
                        w.set(state, !value);
                        let mut d = d.borrow_mut();
                        match get.0 {
                            0 => d.enabled = !value,
                            1 => d.billboard = !value,
                            2 => d.sphere = !value,
                            3 => d.motion = !value,
                            4 => d.frozen = !value,
                            _ => d.quantity_only = !value,
                        }
                    },
                );
            });
        }
        let row = crate::parts::row(w, page);
        let distance = w.signal(Arc::<str>::from(d.distance.as_str()));
        look::status(w, row, "At a distance", move |w| w.get(distance));
        for policy in ["thumbnail", "hide", "live"] {
            let d = draft.clone();
            crate::parts::castle_button(w, row, policy, move |w| {
                d.borrow_mut().distance = policy.into();
                w.set(distance, policy.into());
            });
        }
        drop(d);
        look::label(w, page, look::BODY, look::INK, "Local surface source");
        let code = w.node(
            page,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fixed(320.)),
            Visual::NONE,
        );
        lince_components::editor::editor(doc.clone(), w.mono_face, 14.)(w, item, code);
        let apply = submit.clone();
        let d = draft.clone();
        let doc = doc.clone();
        crate::parts::castle_button(
            w,
            page,
            if record_override {
                "Save Record override"
            } else {
                "Apply appearance"
            },
            move |w| {
                let result = (|| {
                    let raw = |n| w.field_text(n).unwrap_or("").trim().to_owned();
                    let mut next = d.borrow().clone();
                    next.organ = raw(organ);
                    next.record = raw(reference);
                    next.effect_id = raw(effect);
                    next.quantity = raw(qty);
                    next.source = doc.borrow().text();
                    let number = |n| {
                        raw(n)
                            .parse::<f32>()
                            .map_err(|_| "Enter numeric dimensions".to_string())
                    };
                    next.size = number(size)?;
                    next.gap = number(gap)?;
                    next.elevation = number(elevation)?;
                    next.min_pixels = number(pixels)?;
                    if !next.valid() {
                        return Err(
                            "Use size 32–256, gap 0–64, elevation 0–256 and threshold 8–128".into(),
                        );
                    }
                    apply(w, Some(next.clone()))?;
                    *d.borrow_mut() = next;
                    Ok::<_, String>(())
                })();
                w.set(
                    status,
                    result
                        .err()
                        .unwrap_or_else(|| "Appearance saved".into())
                        .into(),
                );
            },
        );
        let reset = submit.clone();
        crate::parts::castle_button(
            w,
            page,
            if record_override {
                "Use Castle defaults"
            } else {
                "Remove appearance"
            },
            move |w| {
                let r = reset(w, None);
                w.set(
                    status,
                    r.err().unwrap_or_else(|| "Appearance reset".into()).into(),
                );
            },
        );
        look::status(w, page, "Appearance status", move |w| w.get(status));
    })
}
