use super::*;
use lince_content::world::Stroke;

#[derive(Debug, PartialEq)]
struct Window {
    minutes: u64,
    reset: u64,
    remaining: f64,
    tokens: Option<u64>,
    observed: u64,
}

impl Window {
    fn read(data: &Value, now: u64) -> Option<Self> {
        let minutes = data["window_minutes"].as_u64()?;
        let reset = data["reset_at"].as_u64()?;
        let used = data["used_percent"].as_f64()?;
        if !(1..=44640).contains(&minutes) || !(0.0..=100.).contains(&used) || reset <= now {
            return None;
        }
        Some(Self {
            minutes,
            reset,
            remaining: 100. - used,
            tokens: data["remaining_tokens"].as_u64(),
            observed: data["at"].as_u64()?,
        })
    }

    fn target(&self, now: u64) -> f64 {
        (100. * self.reset.saturating_sub(now) as f64 / (self.minutes * 60) as f64).min(100.)
    }

    fn period(&self) -> String {
        match self.minutes {
            300 => "5h".into(),
            10080 => "Week".into(),
            40320..=44640 => "Month".into(),
            m if m % 1440 == 0 => format!("{}d", m / 1440),
            m if m % 60 == 0 => format!("{}h", m / 60),
            m => format!("{m}m"),
        }
    }

    fn label(&self, now: u64) -> String {
        format!(
            "{} {:.0}%/{:.0}%",
            self.period(),
            self.remaining,
            self.target(now)
        )
    }
}

pub(super) fn summary(plan: &Value, now: u64) -> String {
    let mut windows = array(&plan["windows"])
        .iter()
        .filter_map(|v| Window::read(v, now))
        .collect::<Vec<_>>();
    windows.sort_by_key(|w| w.minutes);
    windows
        .iter()
        .map(|w| w.label(now))
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn now() -> u64 {
    chrono::Utc::now().timestamp().max(0) as u64
}

fn date(timestamp: u64) -> String {
    chrono::DateTime::from_timestamp(timestamp as i64, 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%b %-d, %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

fn graph(w: &mut World, parent: NodeIdx, window: &Window, data: &Value, now: u64) {
    let width = 248.;
    let height = 88.;
    let chart = w.owner_node(
        parent,
        NodeKind::Box,
        LayoutStyle::default().fixed(width + 12., height + 12.),
        Visual {
            fill: CONTROL,
            radius: 6.,
            ..Visual::NONE
        },
    );
    let point = |at: u64, left: f64| {
        [
            6. + width * (1. - window.target(at) as f32 / 100.),
            6. + height * (1. - left.clamp(0., 100.) as f32 / 100.),
        ]
    };
    let mut points: Vec<_> = array(&data["samples"])
        .iter()
        .filter_map(|pair| Some(point(pair[0].as_u64()?, pair[1].as_f64()?)))
        .collect();
    let last = point(window.observed, window.remaining);
    points.push(last);
    let target = point(now, window.target(now));
    w.effect(move |w| {
        w.track_theme();
        let actual = lince_controls::theme::literal(w, look::ACCENT);
        let expected = lince_controls::theme::literal(w, SECONDARY);
        let grid = lince_controls::theme::literal(w, QUIET_EDGE);
        let mut lines = vec![
            Stroke {
                a: [target[0], 6.],
                b: [target[0], 6. + height],
                width: 1.,
                colour: grid,
            },
            Stroke {
                a: [6., 6.],
                b: [6. + width, 6. + height],
                width: 1.5,
                colour: expected,
            },
        ];
        for pair in points.windows(2) {
            if pair[0] != pair[1] {
                lines.push(Stroke {
                    a: pair[0],
                    b: pair[1],
                    width: 2.,
                    colour: actual,
                });
            }
        }
        for ([x, y], colour) in [(target, expected), (last, actual)] {
            lines.push(Stroke {
                a: [x - 1., y],
                b: [x + 1., y],
                width: 5.,
                colour,
            });
        }
        w.untrack(|w| w.set_strokes(chart, lines.into()));
    });
}

pub(super) fn show(w: &mut World, body: NodeIdx, plan: &Value, now: u64) {
    let mut windows = array(&plan["windows"])
        .iter()
        .filter_map(|v| Window::read(v, now).map(|window| (window, v)))
        .collect::<Vec<_>>();
    windows.sort_by_key(|(window, _)| window.minutes);
    if windows.is_empty() {
        caption(w, body, "No current plan window reported by the provider.");
    }
    for (window, data) in windows {
        let col = look::column(w, body, 5.);
        let tokens = window
            .tokens
            .map_or(String::new(), |n| format!(" · {n} tokens"));
        let left = format!(
            "{} · {:.1}% left{tokens}",
            window.period(),
            window.remaining
        );
        words(
            w,
            col,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            look::text(look::BODY, look::INK),
            &left,
        );
        let target = window.target(now);
        caption(
            w,
            col,
            &format!(
                "Even pace {target:.1}% · {:+.1} percentage points",
                window.remaining - target
            ),
        );
        if plan["history"] == true {
            graph(w, col, &window, data, now);
            caption(
                w,
                col,
                "100% at start · 0% at reset. The diagonal shows even usage.",
            );
        }
        caption(
            w,
            col,
            &format!(
                "Observed {} · resets {}",
                date(window.observed),
                date(window.reset)
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_minutes_drive_each_target_and_expired_limits_disappear() {
        for (minutes, name) in [(300u64, "5h"), (10080, "Week"), (43200, "Month")] {
            let end = 2000000000u64;
            let start = end - minutes * 60;
            let data =
                json!({"window_minutes":minutes, "reset_at":end, "at":start, "used_percent":24.});
            let window = Window::read(&data, start).unwrap();
            assert_eq!(window.period(), name);
            assert_eq!(window.target(start), 100.);
            assert_eq!(window.target(end), 0.);
            assert_eq!(window.label((start + end) / 2), format!("{name} 76%/50%"));
            assert!(Window::read(&data, end).is_none());
        }
    }
}
