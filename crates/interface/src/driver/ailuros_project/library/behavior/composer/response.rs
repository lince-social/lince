//! A small test fixture uses the same solver as the bench. Freeze its inputs
//! on the content thread and publish the samples only to the originating edit.
use super::*;
use crate::driver::ailuros_project::{studies::jobs::Permit, view_of};
use model::{
    Analysis, Inputs, Origin, Supplied,
    sweep::{Response, Stimulus},
};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) struct Plot {
    data: Response,
    reference: Option<Response>,
    description: String,
}
struct Fixture {
    stimulus: Stimulus,
    settings: Inputs,
    reference: Option<Response>,
    tolerance: f64,
    description: String,
}
impl Fixture {
    fn read(
        d: &Definition,
        [
            plus,
            minus,
            tap,
            load,
            source,
            control,
            supply,
            lo,
            hi,
            count,
            other,
            x_unit,
            y_unit,
            reference,
            tol,
        ]: [String; 15],
    ) -> Result<Self, String> {
        let stimulus = Stimulus {
            plus,
            minus,
            tap: (!tap.is_empty()).then_some(tap),
            load_ohms: (!load.is_empty())
                .then(|| number(&load, "Meter resistance"))
                .transpose()?,
            source_ohms: number(&source, "Series resistance")?,
            control: (!control.is_empty()).then_some(control),
            supply_v: number(&supply, "Voltage")?,
            range: [number(&lo, "Start")?, number(&hi, "Stop")?],
            count: count
                .parse::<usize>()
                .map_err(|_| "Choose 2–129 samples.")?,
        };
        let mut settings = Inputs::new(d, 1, Analysis::Dc);
        if other.len() > 1024 {
            return Err("Check the fixed input settings.".into());
        }
        for setting in other.split(',').filter(|s| !s.trim().is_empty()) {
            let (name, raw) = setting
                .split_once('=')
                .ok_or("Separate settings as track=10000,closed=true.")?;
            let name = name.trim();
            if stimulus.control.as_deref() == Some(name) || settings.values.contains_key(name) {
                return Err(format!("Input {name} is already supplied."));
            }
            let input = match d.controls.get(name) {
                Some(model::ControlSpec::Boolean { .. }) => {
                    Supplied::flag(flag(raw)?, Origin::Stimulus)
                }
                Some(_) => Supplied::number(number(raw, name)?, Origin::Stimulus),
                None if d.parameters.contains_key(name) => {
                    Supplied::number(number(raw, name)?, Origin::Component)
                }
                None => return Err(format!("Undeclared input {name}")),
            };
            settings.values.insert(name.to_owned(), input);
        }
        let reference = if reference.is_empty() {
            None
        } else {
            Some(Response {
                x_unit,
                y_unit,
                points: pairs(&reference)?,
            })
        };
        let tolerance = if reference.is_some() {
            number(&tol, "Absolute tolerance")?
        } else {
            0.
        };
        let observed = stimulus
            .tap
            .as_ref()
            .map(|s| format!("voltage on {s}"))
            .unwrap_or_else(|| format!("current into {}", stimulus.plus));
        let driven = stimulus
            .control
            .as_ref()
            .map(|s| format!("{s} with {} V", stimulus.supply_v))
            .unwrap_or_else(|| "supply voltage".into());
        let description = format!(
            "{} r{} · {} against {} · {driven} → {observed} · series {} Ω · load {} · fixed inputs {}",
            d.id,
            d.revision,
            stimulus.plus,
            stimulus.minus,
            stimulus.source_ohms,
            stimulus
                .load_ohms
                .map(|r| format!("{r} Ω"))
                .unwrap_or_else(|| "open".into()),
            if other.is_empty() { "defaults" } else { &other }
        );
        Ok(Self {
            stimulus,
            settings,
            reference,
            tolerance,
            description,
        })
    }
    fn run(self, d: &Definition) -> Result<Plot, String> {
        let data = self.stimulus.solve(d, &self.settings)?;
        let mut description = self.description;
        if let Some(r) = &self.reference {
            let result = data.compare(r, self.tolerance)?;
            let first = match result.first_outside {
                None => "all within tolerance".to_owned(),
                Some(i) => format!(
                    "first disagreement at {} {} · model {} vs reference {}",
                    data.points[i][0], data.x_unit, data.points[i][1], r.points[i][1]
                ),
            };
            description.push_str(&format!(
                "\nMaximum difference {:.6e} {} · tolerance {} · {first}",
                result.maximum, data.y_unit, self.tolerance
            ));
        }
        Ok(Plot {
            data,
            reference: self.reference,
            description,
        })
    }
}
fn launch(
    w: &mut World,
    v: &Rc<Castle>,
    s: &Rc<Shared>,
    form: [String; 15],
) -> Result<String, String> {
    static REQUEST: AtomicU64 = AtomicU64::new(1);
    let mut ed = s.work.library.composer.borrow_mut();
    let d = ed.graph()?.definition()?;
    let fixture = Fixture::read(&d, form)?;
    let permit = Permit::enter(&s.project.0, "Behavior response")?;
    let attachment = w.get(v.attached);
    let id = v.item;
    let request = REQUEST.fetch_add(1, Ordering::Relaxed);
    let digest = ed.current()?;
    let poster = w.poster();
    let owner = s.project.clone();
    std::thread::Builder::new()
        .name("ailuros-response".into())
        .spawn(move || {
            let answer = fixture.run(&d);
            poster.post(move |w: &mut World| {
                drop(permit);
                let Some(v) = view_of(w, id) else { return };
                let Some(s) = v.shared(w) else { return };
                if s.project != owner || w.get(v.attached) != attachment {
                    return;
                }
                let mut editor = s.work.library.composer.borrow_mut();
                if editor.request != request || editor.current().ok().as_ref() != Some(&digest) {
                    return;
                }
                let message = match answer {
                    Err(e) => format!("Response refused · {e}"),
                    Ok(plot) => {
                        let n = plot.data.points.len();
                        editor.response = Some(plot);
                        format!("Response ready · {n} points")
                    }
                };
                drop(editor);
                s.changed(w);
                v.say(w, message);
            })
        })
        .map_err(|e| format!("Could not start the response calculation · {e}"))?;
    ed.request = request;
    ed.response = None;
    Ok("Computing the behavior response…".into())
}

fn axis(v: f64, lo: f64, hi: f64) -> f64 {
    if lo == hi {
        return 0.5;
    }
    let span = hi - lo;
    if span.is_finite() {
        ((v - lo) / span).clamp(0., 1.)
    } else {
        ((v * 0.5 - lo * 0.5) / (hi * 0.5 - lo * 0.5)).clamp(0., 1.)
    }
}
impl Plot {
    fn bounds(&self) -> ([f64; 2], [f64; 2]) {
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for p in self
            .data
            .points
            .iter()
            .chain(self.reference.iter().flat_map(|r| &r.points))
        {
            for i in 0..2 {
                low[i] = low[i].min(p[i]);
                high[i] = high[i].max(p[i]);
            }
        }
        (low, high)
    }
}
pub(super) fn controls(w: &mut World, p: NodeIdx, v: &Rc<Castle>) {
    let form = fields(
        w,
        p,
        [
            ("Drive terminal", "A", 88.),
            ("Return terminal", "B", 88.),
            ("Meter terminal", "", 88.),
            ("Load Ω", "", 94.),
            ("Source Ω", "0", 88.),
            ("Sweep control", "", 130.),
            ("Fixed supply V", "5", 90.),
            ("Sweep start", "-0.1", 88.),
            ("Sweep stop", "0.1", 88.),
            ("Points", "3", 62.),
            ("Other inputs", "", 185.),
            ("Reference X unit", "volt", 90.),
            ("Reference Y unit", "ampere", 90.),
            ("Reference pairs", "", 240.),
            ("Absolute tolerance", "0.000001", 125.),
        ],
    );
    look::status(w, p, "DC fixture", |_| {
        "Leave the sweep control blank for a voltage sweep. A two-terminal test measures current. Add a third terminal to measure voltage. Use SI settings such as track=10000,closed=true and reference pairs x,y separated by semicolons.".into()
    });
    let row = look::wrap_row(w, p);
    action(w, row, v, "Plot response", move |w, v, s| {
        let frozen = values(w, form);
        launch(w, v, s, frozen)
    });
    action(w, row, v, "Keep as reference", move |w, _, s| {
        let ed = s.work.library.composer.borrow();
        let r = &ed.response.as_ref().ok_or("Plot the response first.")?.data;
        w.set_field_text(form[11], &r.x_unit);
        w.set_field_text(form[12], &r.y_unit);
        w.set_field_text(
            form[13],
            &r.points
                .iter()
                .map(|[x, y]| format!("{x},{y}"))
                .collect::<Vec<_>>()
                .join("; "),
        );
        Ok("The last calculation is now the comparison curve. Plot a second response at the same points.".into())
    });
    diagram::picture(w, p, v, "Calculated and reference response", |c, _, ed| {
        let Some(plot) = &ed.response else { return };
        let ([left, bottom], [right, top]) = plot.bounds();
        let point = |[x, y]: [f64; 2]| {
            [
                16 + (axis(x, left, right) * 416.).round() as i64,
                246 - (axis(y, bottom, top) * 228.).round() as i64,
            ]
        };
        let dim = [57, 68, 79, 255];
        for i in 0..=4 {
            c.line([16 + i * 104, 18], [16 + i * 104, 246], dim);
            c.line([16, 18 + i * 57], [432, 18 + i * 57], dim);
        }
        if bottom <= 0. && top >= 0. {
            c.line(point([left, 0.]), point([right, 0.]), [161, 171, 186, 255]);
        }
        if left <= 0. && right >= 0. {
            c.line(point([0., bottom]), point([0., top]), [161, 171, 186, 255]);
        }
        for pair in plot.data.points.windows(2) {
            c.line(point(pair[0]), point(pair[1]), diagram::BLUE);
        }
        for p in &plot.data.points {
            c.disc(point(*p), 2, diagram::BLUE, true);
        }
        if let Some(r) = &plot.reference {
            for p in &r.points {
                let [x, y] = point(*p);
                c.rect([x - 4, y - 4], [x + 4, y + 4], diagram::GOLD, false);
            }
        }
    });
    show_value(w, p, v, "Response comparison", |ed| {
        let plot = ed
            .response
            .as_ref()
            .ok_or("Choose a stimulus and plot a response.")?;
        let ([x0, y0], [x1, y1]) = plot.bounds();
        Ok(format!(
            "{}\n● model · □ reference · X {x0} to {x1} {} · Y {y0:.6e} to {y1:.6e} {}",
            plot.description, plot.data.x_unit, plot.data.y_unit
        ))
    });
    let [page] = fields(w, p, [("Sample page", "1", 62.)]);
    let view = v.clone();
    look::status(w, p, "Response samples", move |w| {
        let Some(s) = view.shared(w) else {
            return "".into();
        };
        let _ = w.get(s.turn);
        let ed = s.work.library.composer.borrow();
        let Some(plot) = &ed.response else {
            return "No current samples".into();
        };
        let pages = plot.data.points.len().div_ceil(8);
        let n = string(w, page)
            .parse::<usize>()
            .unwrap_or(1)
            .clamp(1, pages);
        let mut rows = vec![format!("Page {n}/{pages}")];
        for (i, [x, y]) in plot
            .data
            .points
            .iter()
            .enumerate()
            .skip((n - 1) * 8)
            .take(8)
        {
            let extra = plot
                .reference
                .as_ref()
                .map(|r| format!(" · reference {:.9e}", r.points[i][1]))
                .unwrap_or_default();
            rows.push(format!(
                "{x} {} → {y:.9e} {}{extra}",
                plot.data.x_unit, plot.data.y_unit
            ));
        }
        rows.join("\n").into()
    });
}
