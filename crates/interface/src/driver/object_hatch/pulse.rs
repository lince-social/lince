use super::*;
use lince_content::effect_preview::Preview;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(super) struct Pulse {
    x: f64,
    y: f64,
    radius: f64,
    period_s: f64,
}
impl Default for Pulse {
    fn default() -> Self {
        Self {
            x: 0.5,
            y: 0.5,
            radius: 0.45,
            period_s: 2.,
        }
    }
}
impl Pulse {
    fn valid(&self) -> bool {
        (0.0..=1.).contains(&self.x)
            && (0.0..=1.).contains(&self.y)
            && (0.001..=2.).contains(&self.radius)
            && (0.02..=3600.).contains(&self.period_s)
    }
    fn shader(&self, captured: Option<f64>) -> String {
        let time = captured.map_or_else(|| "t".to_owned(), |s| format!("{s:.8}"));
        format!(
            "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {{ let r = length(uv - vec2<f32>({:.8}, {:.8})) / {:.8}; let phase = fract({time} / {:.8}); let pulse = (1.0 - smoothstep(0.0, 0.15, abs(r - phase))) * (1.0 - smoothstep(0.85, 1.0, r)); return vec4<f32>(0.10 + pulse * 0.8, 0.15 + pulse * 0.4, 0.22 + pulse * 0.1, 1.0); }}",
            self.x, self.y, self.radius, self.period_s
        )
    }
}
pub(super) fn controls(w: &mut World, p: NodeIdx, cfg: Signal<Config>) {
    let initial = w.get(cfg).pulse;
    let draft = w.signal(initial.clone());
    let captured = w.signal(None::<f64>);
    let inputs = look::wrap_row(w, p);
    let mut field = |(name, n)| {
        let cell = look::form_column(w, inputs, 110.);
        numeric(w, cell, name, n)
    };
    let fields = [
        ("Pulse origin X", initial.x),
        ("Pulse origin Y", initial.y),
        ("Falloff radius", initial.radius),
        ("Pulse period (s)", initial.period_s),
    ]
    .map(&mut field);
    let instant = field(("Captured time (s)", 0.));
    let status = w.signal(Arc::<str>::from(
        "Edit the normalized origin, radius and pulse period.",
    ));
    let row = look::wrap_row(w, p);
    for name in [
        "Preview pulse",
        "Save pulse",
        "Cancel pulse",
        "Replay captured time",
        "Animate pulse",
    ] {
        look::button(w, row, name, move |w| {
            let result = (|| -> Result<&str, &str> {
                if name == "Cancel pulse" {
                    let source = w.get(cfg).pulse;
                    w.set(draft, source);
                    return Ok("Showing saved curve.");
                }
                if name == "Animate pulse" {
                    w.set(captured, None);
                    return Ok("Stage time drives the shader.");
                }
                if name == "Replay captured time" {
                    let s = look::field_text(w, instant)
                        .parse::<f64>()
                        .map_err(|_| "Invalid captured time.")?;
                    if !(0.0..=86400.).contains(&s) {
                        return Err("Captured time must be from zero to one day.");
                    }
                    w.set(captured, Some(s));
                    return Ok("Showing the captured input.");
                }
                let [x, y, radius, period_s] =
                    fields.map(|n| look::field_text(w, n).parse().unwrap_or(f64::NAN));
                let pulse = Pulse {
                    x,
                    y,
                    radius,
                    period_s,
                };
                if !pulse.valid() {
                    return Err("Invalid origin, radius or period.");
                }
                if name == "Save pulse" {
                    let mut c = w.get(cfg);
                    c.pulse = pulse.clone();
                    w.set(cfg, c);
                }
                w.set(draft, pulse);
                Ok(if name == "Save pulse" {
                    "Curve saved."
                } else {
                    "Preview only."
                })
            })();
            w.set(status, Arc::from(result.unwrap_or_else(|why| why)));
        });
    }
    let host = look::column(w, p, 0.);
    look::keyed(
        w,
        host,
        move |w| vec![(w.get(draft), w.get(captured))],
        move |w, parent, (pulse, time)| {
            let preview = Preview {
                text: pulse.shader(*time).into(),
                size: [320, 160],
                frozen: time.is_some(),
                effect: u64::from(w.rows.item[parent as usize]),
            };
            w.effect_preview(
                parent,
                LayoutStyle::default().fixed(320., 160.),
                Visual::NONE,
                &preview,
            )
            .unwrap_or_else(|| {
                look::label(
                    w,
                    parent,
                    look::SMALL,
                    look::MUTED,
                    "GPU effect previews are unavailable in this session.",
                )
            })
        },
    );
    look::value_label(
        w,
        p,
        LayoutStyle::default(),
        look::SMALL,
        look::MUTED,
        "Pulse status",
        move |w| w.get(status),
    );
}
