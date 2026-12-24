//! The same controls as in the editors, backed by local signals. The state
//! of each example belongs to the reset scope, including open popups.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    world::World,
};
use lince_controls::{colour, look, popup, schedule, select, slider};
use std::{fmt::Write, rc::Rc, sync::Arc};

pub(super) fn describe(
    w: &World,
    root: NodeIdx,
    last_focus: Option<(NodeIdx, u32)>,
    out: &mut String,
) {
    if w.fields.get(&root).is_some_and(|f| f.field.secret) {
        return;
    }
    if let Some(s) = w.rows.semantics.get(&root) {
        if s.secret {
            return;
        }
        let visible = w.text_of(root).unwrap_or_default();
        let name = s.name.as_deref().unwrap_or(&visible);
        let _ = write!(out, "{:?} · {name}", s.role);
        if let Some((_, _, [x, y, width, height])) = w.region_of(root) {
            let _ = write!(out, " · ({x:.0}, {y:.0}) · {width:.0} × {height:.0} px");
        }
        if !visible.is_empty() && &*visible != name {
            let _ = write!(out, " · {visible}");
        }
        if let Some(v) = &s.value
            && v != &visible
        {
            let _ = write!(out, " · {v}");
        }
        for (state, yes) in [
            (
                "last focused",
                last_focus == Some((root, w.rows.ver[root as usize])),
            ),
            ("selected", s.selected == Some(true)),
            ("checked", s.checked == Some(true)),
            ("disabled", s.disabled),
            ("expanded", s.expanded == Some(true)),
        ] {
            if yes {
                let _ = write!(out, " · {state}");
            }
        }
        out.push('\n');
    }
    for child in w.rows.children(root) {
        describe(w, child, last_focus, out);
    }
}

// Change the preview's accessible name in place. Translating an example
// must leave a partially typed number, selection and undo history intact.
fn local_name(w: &mut World, n: NodeIdx, pt: Signal<bool>, en: &'static str, br: &'static str) {
    w.effect(move |w| {
        let name = if w.get(pt) { br } else { en };
        if let Some(s) = w.rows.semantics.get_mut(&n)
            && s.name.as_deref() != Some(name)
        {
            s.name = Some(name.into());
            w.sem_dirty.insert(n);
        }
    });
}

fn caption(w: &mut World, parent: NodeIdx, pt: Signal<bool>, en: &'static str, br: &'static str) {
    let label = look::value_label(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::SMALL,
        look::INK,
        en,
        move |w| if w.get(pt) { br.into() } else { en.into() },
    );
    local_name(w, label, pt, en, br);
}

fn preview_input(
    w: &mut World,
    parent: NodeIdx,
    pt: Signal<bool>,
    names: [&'static str; 2],
    initial: &str,
    limit: usize,
) -> NodeIdx {
    let [en, br] = names;
    caption(w, parent, pt, en, br);
    let field = look::input(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        en,
        initial,
        limit,
    );
    local_name(w, field, pt, en, br);
    field
}

pub(super) fn range(w: &mut World, sample: NodeIdx, pt: Signal<bool>) {
    let value = w.signal(2.5);
    let def = slider::SliderDef::new(-10., 10., 0.25, 2, " V");
    caption(w, sample, pt, "Potential (V)", "Potencial (V)");
    if let Some(track) = slider::slider(w, sample, "Potential", def.clone(), value) {
        local_name(w, track, pt, "Potential", "Potencial");
    }
    let f = preview_input(
        w,
        sample,
        pt,
        ["Exact potential (V)", "Potencial exato (V)"],
        "2.50",
        32,
    );
    let invalid = w.signal(false);
    // A slider step accepts a new value. A submitted equivalent spelling
    // (including a decimal comma) can stay in the editor with its caret.
    w.effect(move |w| {
        let v = w.get(value);
        let raw = look::field_text(w, f);
        if raw.trim().replace(',', ".").parse::<f64>().ok() != Some(v) {
            look::sync_field(w, f, &format!("{v:.2}"));
        }
        w.set(invalid, false);
    });
    let apply = Rc::new(move |w: &mut World| {
        let raw = look::field_text(w, f);
        let exact = raw
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|&v| def.snap(v) == Some(v));
        w.set(invalid, exact.is_none());
        if let Some(v) = exact {
            w.set(value, v);
        } else {
            w.focus_field(f);
        }
    });
    let submit = apply.clone();
    look::on_submit(w, f, move |w| submit(w));
    let button = look::bound_button(
        w,
        sample,
        "Apply potential",
        move |w| {
            if w.get(pt) {
                "Aplicar potencial".into()
            } else {
                "Apply potential".into()
            }
        },
        move |w| apply(w),
    );
    local_name(w, button, pt, "Apply potential", "Aplicar potencial");
    look::status(w, sample, "Potential status", move |w| {
        match (w.get(invalid), w.get(pt)) {
            (true, true) => "Use valores de −10 a 10 V em passos de 0,25 V".into(),
            (true, false) => "Use −10 to 10 V in steps of 0.25 V".into(),
            (false, true) => format!("Aplicado · {:.2} V", w.get(value)).into(),
            (false, false) => format!("Applied · {:.2} V", w.get(value)).into(),
        }
    });
}

pub(super) fn color(w: &mut World, sample: NodeIdx, pt: Signal<bool>) {
    let color = w.signal([42, 112, 186, 160]);
    caption(
        w,
        sample,
        pt,
        "Sample color (hex with alpha)",
        "Cor da amostra (hexadecimal com alfa)",
    );
    colour::colour_picker(w, sample, "Sample", color, true);
    look::report(w, sample, "Accepted color", move |w| {
        let c = w.get(color);
        let label = if w.get(pt) { "Opacidade" } else { "Opacity" };
        format!(
            "{} · {label} {:.0}%",
            colour::format_hex(c),
            f32::from(c[3]) * 100. / 255.
        )
        .into()
    });
}

pub(super) fn dates(w: &mut World, sample: NodeIdx, pt: Signal<bool>) {
    let field = preview_input(
        w,
        sample,
        pt,
        ["Scheduled date or instant", "Data ou instante agendado"],
        "2026-06-15",
        64,
    );
    let row = look::wrap_row(w, sample);
    lince_boards::date_picker::date_choice(
        w,
        row,
        "Choose sample day",
        Rc::new(move |w| {
            let (y, m, d) = schedule::parse_date(w.field_text(field)?.get(..10)?)?;
            i32::try_from(schedule::days_from_civil(y, m, d)).ok()
        }),
        Rc::new(move |w, day| {
            let (y, m, d) = schedule::civil_from_days(i64::from(day));
            w.set_field_text(field, &format!("{y:04}-{m:02}-{d:02}"));
        }),
    );
    schedule::schedule_button(w, row, schedule::Target::Field(field));
    look::status(w, sample, "Date interpretation", move |w| {
        let Some((date, _)) = w.field_value(field) else {
            return "".into();
        };
        match (schedule::parse_value(date.trim()), w.get(pt)) {
            (Ok(schedule::TimeValue::Date(_)), false) => "All day",
            (Ok(schedule::TimeValue::Date(_)), true) => "Dia inteiro",
            (Ok(schedule::TimeValue::Instant(_)), false) => "Timed event",
            (Ok(schedule::TimeValue::Instant(_)), true) => "Evento com horário",
            (Err(_), false) => "Use YYYY-MM-DD or a time with an offset",
            (Err(_), true) => "Use AAAA-MM-DD ou um horário com fuso",
        }
        .into()
    });
}

pub(super) fn table(w: &mut World, sample: NodeIdx, pt: Signal<bool>) {
    let selected = w.signal(0usize);
    w.effect(move |w| {
        let pt = w.get(pt);
        let names = if pt {
            ["Tensão da amostra", "Duração do experimento", "Temperatura"]
        } else {
            ["Sample voltage", "Experiment duration", "Temperature"]
        };
        w.untrack(|w| {
            let (left, right) = if pt {
                ("Medição", "Leitura")
            } else {
                ("Measurement", "Reading")
            };
            look::table_header(w, sample, left, right);
            for (i, value) in ["5 V", "5 s", "23.5 °C"].into_iter().enumerate() {
                look::data_row(
                    w,
                    sample,
                    names[i],
                    move |_| value.into(),
                    move |w| w.get(selected) == i,
                    move |w| w.set(selected, i),
                );
            }
            look::report(w, sample, "Selected reading", move |w| {
                names[w.get(selected)].into()
            });
        });
    });
}

pub(super) fn panels(w: &mut World, sample: NodeIdx, pt: Signal<bool>) {
    let saved = w.signal(0usize);
    let names = move |pt| {
        if pt {
            ["Padrão", "Compacta"]
        } else {
            ["Default", "Compact"]
        }
    };
    caption(w, sample, pt, "Reading density", "Densidade de leitura");
    popup::panel_button(
        w,
        sample,
        "Edit density",
        [320., 270.],
        Rc::new(move |w, item, body| {
            let draft = w.signal(w.peek(saved).unwrap_or_default());
            let pt = w.peek(pt).unwrap_or_default();
            let label = if pt { "Densidade" } else { "Density" };
            look::paragraph(w, body, look::SMALL, look::INK, label);
            let toggle = select(
                w,
                body,
                label,
                names(pt).into_iter().map(Arc::from).collect(),
                draft,
            );
            let row = look::wrap_row(w, body);
            look::button(
                w,
                row,
                if pt { "Aplicar" } else { "Apply density" },
                move |w| {
                    if let Some(value) = w.peek(draft) {
                        w.set(saved, value);
                    }
                    popup::close(w, item);
                },
            );
            look::button(w, row, if pt { "Cancelar" } else { "Cancel" }, move |w| {
                popup::close(w, item)
            });
            w.set_focus(Some(toggle));
        }),
    );
    look::report(w, sample, "Saved density", move |w| {
        names(w.get(pt))[w.get(saved)].into()
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Ready,
    Pending,
    Failed,
    Stale,
    Cancelled,
    Saved,
    Undone,
}

pub(super) fn progress(w: &mut World, sample: NodeIdx, pt: Signal<bool>) {
    let phase = w.signal(Phase::Ready);
    let pending = w.signal(false);
    let committed = w.signal(0u64);
    let start = look::guarded_button(w, sample, "Start operation", pending, move |w| {
        w.set(pending, true);
        w.set(phase, Phase::Pending);
    });
    let row = look::wrap_row(w, sample);
    w.effect(move |w| {
        let busy = w.get(pending);
        let pt = w.get(pt);
        let n = w.get(committed);
        w.untrack(|w| {
            if busy {
                for (label, br, result) in [
                    ("Finish", "Concluir", Phase::Saved),
                    ("Refuse", "Recusar", Phase::Failed),
                    ("Mark stale", "Desatualizar", Phase::Stale),
                    ("Cancel", "Cancelar", Phase::Cancelled),
                ] {
                    look::button(w, row, if pt { br } else { label }, move |w| {
                        if w.peek(pending) != Some(true) {
                            return;
                        }
                        w.set(pending, false);
                        if result == Phase::Saved {
                            w.set(committed, n + 1);
                        }
                        w.set(phase, result);
                        w.set_focus(Some(start));
                    });
                }
            } else if n > 0 {
                look::button(w, row, if pt { "Desfazer" } else { "Undo" }, move |w| {
                    if w.peek(committed) == Some(n) && w.peek(pending) == Some(false) {
                        w.set(committed, n - 1);
                        w.set(phase, Phase::Undone);
                        w.set_focus(Some(start));
                    }
                });
            }
        });
    });
    look::progress(w, sample, "Operation status", move |w| {
        let phase = w.get(phase);
        let (en, br, amount) = match phase {
            Phase::Ready => ("Ready", "Pronto", None),
            Phase::Pending => (
                "Waiting for confirmation",
                "Aguardando confirmação",
                Some((1, 2)),
            ),
            Phase::Saved => ("Saved", "Salvo", Some((2, 2))),
            Phase::Cancelled => ("Cancelled", "Cancelado", None),
            Phase::Failed => ("Refused · try again", "Recusado · tente novamente", None),
            Phase::Stale => ("Outdated · start again", "Desatualizado · reinicie", None),
            Phase::Undone => ("Undone", "Desfeito", None),
        };
        (Arc::from(if w.get(pt) { br } else { en }), amount)
    });
    look::report(w, sample, "Saved revisions", move |w| {
        let label = if w.get(pt) {
            "Revisões salvas"
        } else {
            "Saved revisions"
        };
        format!("{label} · {}", w.get(committed)).into()
    });
}
