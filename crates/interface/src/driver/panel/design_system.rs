//! The Laboratory's control reference. Its popup owns the preview theme,
//! editor drafts and example actions. Nothing is bound to the workspace.

use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{LayoutStyle, Sizing},
    vocab::ItemId,
    world::World,
};
use lince_controls::{
    icon::{self, Icon},
    look, popup, select,
    theme::{self, ColorScheme, ThemeSettings, Token, TokenOverrides, TokenValue},
};
use std::{rc::Rc, sync::Arc};

mod examples;

const TITLE: &str = "Design system";
// Workspace theme classes are consecutive from 1. Only one Laboratory popup
// can own this private class, and its menus inherit it while open.
const PREVIEW_CLASS: u64 = u64::MAX;

pub(super) fn button(w: &mut World, header: NodeIdx) {
    popup::panel_with_setup(
        w,
        header,
        TITLE,
        [680., 760.],
        |w, item| {
            let table = theme::table(&ThemeSettings::default(), None, &TokenOverrides::default());
            w.set_item_theme(item, Some((PREVIEW_CLASS, table)));
        },
        Rc::new(show),
    );
}

struct Entry {
    name: &'static str,
    task: &'static str,
    keys: &'static str,
    builder: &'static str,
    roles: &'static str,
    uses: &'static str,
    check: &'static str,
    replay: &'static str,
    mount: fn(&mut World, NodeIdx, Signal<bool>),
}

const ENTRIES: &[Entry] = &[
    Entry {
        name: "Dropdown",
        task: "Choose one value from a list. The bar marks the saved choice, even when another row has focus.",
        keys: "Open the menu and press Tab to focus the first row. Arrows move, Enter chooses and Escape cancels.",
        builder: "controls/src/dropdown.rs · select, dropdown, with_preview",
        roles: "Ink, Surface, Selected, Choice padding",
        uses: "records/src/assign.rs · records/src/ext.rs · workspace/src/customization.rs",
        check: "controls/tests/controls.rs · dd_the_mandatory_cases_steps_on_a_dropdown",
        replay: "design-system-dropdown.case",
        mount: choices,
    },
    Entry {
        name: "Fields",
        task: "Enter numbers with units or a path. The visible caption names the field. Width and input limits are independent.",
        keys: "Tab between inputs. Clear a number and press Enter to try validation. Correct it and apply again.",
        builder: "controls/src/look.rs · sized_field, FieldWidth, on_submit",
        roles: "Small, Ink, Input, Input padding, Border",
        uses: "interface/src/driver/science_study.rs · sync/src/organ/forms.rs",
        check: "interface/cases/design-labels.case",
        replay: "design-system-fields.case",
        mount: fields,
    },
    Entry {
        name: "Actions",
        task: "Run a command once. Disable it during confirmation and name every icon action.",
        keys: "Tab to a button. Use Enter or Space to activate it. Confirm or cancel the pending change.",
        builder: "controls/src/look.rs · guarded_button, toggle_button, wrap_row, status · controls/src/icon.rs · icon_button",
        roles: "Body, Button padding, Control border, Icon size, Icon padding",
        uses: "interface/src/lab_form.rs · sync/src/organ/forms.rs",
        check: "interface/cases/design-heat.case",
        replay: "design-system-actions.case",
        mount: actions,
    },
    Entry {
        name: "Text",
        task: "Read and copy a result. Keep links, drag handles and secret fields outside selectable readouts.",
        keys: "Drag to select a passage, then press Ctrl+C. Click once and press Ctrl+C to copy the entire value.",
        builder: "controls/src/look.rs · copyable_output, report",
        roles: "Body, Ink, Small, Muted",
        uses: "boards/src/threads/message.rs · interface/src/place_form.rs",
        check: "boards/tests/threads.rs · dragging_over_rendered_paragraphs_copies_the_selected_unicode_text",
        replay: "design-system-text.case",
        mount: readout,
    },
    Entry {
        name: "Slider",
        task: "Adjust a quantity in steps or enter an exact value. Check the unit against the readout.",
        keys: "Use arrows for one step, Page Up or Down for a larger step, Home and End for limits. Enter applies the number.",
        builder: "controls/src/slider.rs · slider, SliderDef",
        roles: "Track, Ink, Surface, Control border",
        uses: "workspace/src/customization.rs · interface/src/driver/geist/view.rs",
        check: "controls/tests/controls.rs · sl_keys_presses_and_the_wheel_move_the_value_by_steps",
        replay: "design-system-slider.case",
        mount: examples::range,
    },
    Entry {
        name: "Color",
        task: "Choose a color with opacity. A partial hex value stays editable while the last valid swatch remains visible.",
        keys: "Edit the hex field, or open the swatch and Tab between channels. Escape closes the picker.",
        builder: "controls/src/colour.rs · colour_picker, format_hex",
        roles: "Border, Ink, Surface, Danger",
        uses: "workspace/src/areas/page.rs · records/src/rules.rs",
        check: "controls/tests/controls.rs · cp_invalid_hex_keeps_the_last_colour_and_opaque_pickers_reject_alpha",
        replay: "design-system-color.case",
        mount: examples::color,
    },
    Entry {
        name: "Dates",
        task: "Choose a day in a calendar or edit a scheduled instant with its time zone. The draft stays local.",
        keys: "Tab to a day and press Enter. In Date / time leave time empty for an all-day date. Escape leaves the field unchanged.",
        builder: "boards/src/date_picker.rs · date_choice, date_button · controls/src/schedule.rs · schedule_button",
        roles: "Body, Selected, Choice padding, Input",
        uses: "records/src/create.rs · records/src/view.rs · interface/src/boards.rs",
        check: "controls/tests/controls.rs · se_the_editor_sets_dates_instants_and_folded_times",
        replay: "design-system-dates.case",
        mount: examples::dates,
    },
    Entry {
        name: "Rows",
        task: "Compare readings with the same number but different units. Keep column headings aligned when a name wraps.",
        keys: "Tab between rows. Enter and Space select one reading. Focus alone leaves the choice intact.",
        builder: "controls/src/look/rows.rs · table_cells, table_header, data_row",
        roles: "Body, Small, Selected, Muted, Choice padding",
        uses: "workspace/src/component.rs · interface/src/driver/domains.rs",
        check: "interface/cases/design-system-rows.case",
        replay: "design-system-rows.case",
        mount: examples::table,
    },
    Entry {
        name: "Popups",
        task: "Confirm or abandon a temporary choice inside a dialog with its own menu.",
        keys: "Open the inner menu. Escape closes one layer at a time. Apply saves only the local example.",
        builder: "controls/src/popup.rs · picker, panel_button, escape_closes",
        roles: "Panel, Border, Ink, Panel padding",
        uses: "boards/src/date_picker.rs · controls/src/colour.rs · controls/src/schedule.rs",
        check: "controls/tests/controls.rs · popup_escape_closes_from_a_text_field_made_after_the_popup",
        replay: "design-system-popups.case",
        mount: examples::panels,
    },
    Entry {
        name: "Progress",
        task: "Keep the committed result visible through a pending, refused, stale or cancelled operation.",
        keys: "Start, then choose an outcome. Retry after a refusal. Undo reverts only a completed change.",
        builder: "controls/src/look/rows.rs · progress · controls/src/look.rs · guarded_button",
        roles: "Ink, Divider, Small, Muted, Control border",
        uses: "media-components/src/video.rs · interface/src/study_waiter/controls.rs · interface/src/lab_form.rs",
        check: "interface/cases/design-system-progress.case",
        replay: "design-system-progress.case",
        mount: examples::progress,
    },
];

fn show(w: &mut World, item: ItemId, body: NodeIdx) {
    let scheme = w.signal(0usize);
    let large = w.signal(false);
    let rounded = w.signal(false);
    let narrow = w.signal(false);
    let pt = w.signal(false);
    w.effect(move |w| {
        let settings = ThemeSettings {
            scheme: ColorScheme::ALL[w.get(scheme)],
            ..Default::default()
        };
        let mut own = TokenOverrides::default();
        if w.get(large) {
            own.set(Token::FontSize, TokenValue::Number(22.));
        }
        if w.get(rounded) {
            own.set(Token::ControlRoundness, TokenValue::Number(10.));
        }
        let table = theme::table(&settings, None, &own);
        w.untrack(|w| w.set_item_theme(item, Some((PREVIEW_CLASS, table))));
    });

    let page = w.signal(0usize);
    let search = catalogue(w, body, page);

    look::paragraph(
        w,
        body,
        look::SMALL,
        look::MUTED,
        "Preview theme · only this window",
    );
    select(
        w,
        body,
        "Preview theme",
        ColorScheme::ALL
            .iter()
            .map(|s| Arc::from(s.name()))
            .collect(),
        scheme,
    );
    let row = look::wrap_row(w, body);
    look::toggle_button(w, row, narrow, "Example width", "Wide", "Narrow · 280 px");
    look::toggle_button(w, row, large, "Text size", "Default text", "Large text");
    look::toggle_button(
        w,
        row,
        rounded,
        "Button corners",
        "Theme corners",
        "Rounded corners",
    );
    look::toggle_button(
        w,
        row,
        pt,
        "Example language",
        "English",
        "Português (Brasil)",
    );
    look::button(w, row, "Reset preview", move |w| {
        w.set(scheme, 0);
        for flag in [narrow, large, rounded, pt] {
            w.set(flag, false);
        }
    });

    let example = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column(),
        look::floating_visual(),
    );
    w.effect(move |w| {
        let layout = LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .pad(look::PANEL_PAD)
            .gap(look::COLUMN_GAP);
        let layout = if w.get(narrow) {
            layout.max_w(280.)
        } else {
            layout
        };
        w.set_layout(example, layout);
    });
    let info = look::column(w, body, look::CASTLE_GAP);
    w.effect(move |w| {
        let entry = &ENTRIES[w.get(page)];
        w.untrack(|w| {
            let row = look::wrap_row(w, example);
            look::label(w, row, look::BODY, look::INK, entry.name);
            let reset = w.signal(0u32);
            let inspection = w.signal(Arc::<str>::from(""));
            icon::icon_button(w, row, Icon::Reset, "Reset example", move |w| {
                let next = w.peek(reset).unwrap_or_default().wrapping_add(1);
                w.set(inspection, "".into());
                w.set(reset, next);
            });
            look::paragraph(w, example, look::SMALL, look::MUTED, entry.task);
            let sample = look::column(w, example, look::COLUMN_GAP);
            let last_focus = w.signal(None);
            w.effect(move |w| {
                if let Some(focused) = w.focus_tracked()
                    && w.focus_order_under(sample).contains(&focused)
                {
                    let version = w.rows.ver[focused as usize];
                    w.set(last_focus, Some((focused, version)));
                }
            });
            w.effect(move |w| {
                let _ = w.get(reset);
                w.untrack(|w| (entry.mount)(w, sample, pt));
            });
            look::paragraph(w, example, look::SMALL, look::MUTED, entry.keys);
            let inspect = inspection;
            let tools = look::wrap_row(w, info);
            look::button(w, tools, "Inspect controls", move |w| {
                let size = w.rows.lbox[example as usize];
                let scheme = ColorScheme::ALL[w.peek(scheme).unwrap_or_default()];
                let locale = if w.peek(pt) == Some(true) {
                    "pt-BR"
                } else {
                    "en"
                };
                let mut text = format!(
                    "{} · {} · {locale} · {:.0} × {:.0} px · {} · {} · {}\n",
                    entry.name,
                    scheme.name(),
                    size.w,
                    size.h,
                    if w.peek(large) == Some(true) {
                        "22 px"
                    } else {
                        "Default type"
                    },
                    if w.peek(rounded) == Some(true) {
                        "Rounded"
                    } else {
                        "Theme corners"
                    },
                    entry.replay
                );
                examples::describe(w, sample, w.peek(last_focus).flatten(), &mut text);
                w.set(inspect, text.into());
            });
            look::button(w, tools, "Copy replay", move |w| {
                if let Some((_, case)) = crate::driver::suite::BUNDLED
                    .iter()
                    .find(|(name, _)| *name == entry.replay)
                {
                    w.copy_text(case);
                }
            });
            look::report(w, info, "Control names and bounds", move |w| w.get(inspect));
            for (label, value) in [
                ("Shared code", entry.builder),
                ("Style roles", entry.roles),
                ("Used in", entry.uses),
                ("Related check", entry.check),
                ("Replay", entry.replay),
            ] {
                let n = look::paragraph(
                    w,
                    info,
                    look::SMALL,
                    look::INK,
                    &format!("{label} · {value}"),
                );
                look::copyable_output(w, n);
            }
        });
    });
    w.focus_field(search);
}

fn catalogue(w: &mut World, body: NodeIdx, page: Signal<usize>) -> NodeIdx {
    let search = look::field(w, body, "Find a control or task", "", 128);
    let row = look::wrap_row(w, body);
    // Keep the same buttons and focus while the set of matches stays the same.
    let filter = look::filter_text(w, search);
    let matches = w.memo(move |w| {
        let query = w.read(filter);
        ENTRIES
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| {
                [
                    entry.name,
                    entry.task,
                    entry.builder,
                    entry.keys,
                    entry.roles,
                    entry.uses,
                    entry.check,
                    entry.replay,
                ]
                .iter()
                .any(|s| s.to_lowercase().contains(&query))
                .then_some(i)
            })
            .collect::<Vec<_>>()
    });
    look::on_submit(w, search, move |w| {
        if let [i] = w.read(matches).as_slice() {
            w.set(page, *i);
        }
    });
    w.effect(move |w| {
        let found = w.read(matches);
        w.untrack(|w| {
            if found.is_empty() {
                look::label(w, row, look::SMALL, look::MUTED, "No matching controls");
            }
            for i in found {
                let b = look::button(w, row, ENTRIES[i].name, move |w| w.set(page, i));
                w.effect(move |w| {
                    let selected = w.get(page) == i;
                    look::set_button_selected(w, b, selected);
                });
            }
        });
    });
    search
}

fn choices(w: &mut World, sample: NodeIdx, pt: Signal<bool>) {
    let choice = w.signal(1usize);
    let long_choice = w.signal(48usize);
    w.effect(move |w| {
        let pt = w.get(pt);
        w.untrack(|w| {
            let (name, labels) = if pt {
                ("Estado da tarefa", ["Aberta", "Em andamento", "Concluída"])
            } else {
                ("Task status", ["Open", "In progress", "Done"])
            };
            look::paragraph(w, sample, look::SMALL, look::INK, name);
            select(
                w,
                sample,
                name,
                labels.into_iter().map(Arc::from).collect(),
                choice,
            );
            look::status(w, sample, "Selected task status", move |w| {
                let saved = if pt { "Salvo" } else { "Saved" };
                format!("{saved} · {}", labels[w.get(choice)]).into()
            });

            let name = if pt { "Lista longa" } else { "Long list" };
            let prefix = if pt { "Amostra" } else { "Sample" };
            look::paragraph(w, sample, look::SMALL, look::INK, name);
            let options = (1..=96)
                .map(|i| Arc::from(format!("{prefix} {i:02}")))
                .collect();
            select(w, sample, name, options, long_choice);
        });
    });
}

fn fields(w: &mut World, sample: NodeIdx, pt: Signal<bool>) {
    let drafts = ["5", "5", ""].map(|s| w.signal(Arc::<str>::from(s)));
    let accepted = w.signal([String::from("5"), String::from("5")]);
    let invalid = w.signal(None::<usize>);
    w.effect(move |w| {
        let pt = w.get(pt);
        w.untrack(|w| {
            let labels = if pt {
                [
                    "Tensão (V)",
                    "Duração do experimento (s)",
                    "Caminho opcional do arquivo",
                ]
            } else {
                [
                    "Voltage (V)",
                    "Experiment duration (s)",
                    "Optional file path",
                ]
            };
            let [voltage, duration, _] = [0usize, 1, 2].map(|i| {
                let draft = drafts[i];
                let initial = w.peek(draft).unwrap_or_default();
                let (width, limit) = if i == 2 {
                    (look::FieldWidth::Full, 4096)
                } else {
                    (look::FieldWidth::Columns(16), 128)
                };
                let field = look::sized_field(w, sample, labels[i], &initial, limit, width);
                w.effect(move |w| {
                    if let Some((text, _)) = w.field_value(field) {
                        w.set(draft, text);
                    }
                });
                field
            });
            let apply = move |w: &mut World| {
                let values = [voltage, duration].map(|f| look::field_text(w, f));
                for (i, value) in values.iter().enumerate() {
                    if !value
                        .replace(',', ".")
                        .parse::<f64>()
                        .is_ok_and(f64::is_finite)
                    {
                        w.set(invalid, Some(i));
                        w.focus_field([voltage, duration][i]);
                        return;
                    }
                }
                w.set(invalid, None);
                w.set(accepted, values);
            };
            look::on_submit(w, voltage, apply);
            look::on_submit(w, duration, apply);
            let row = look::wrap_row(w, sample);
            look::button(w, row, if pt { "Aplicar" } else { "Apply" }, apply);
            look::status(w, sample, "Example validation", move |w| {
                if let Some(i) = w.get(invalid) {
                    let help = if pt {
                        "Insira um número"
                    } else {
                        "Enter a number"
                    };
                    format!("{help} · {}", labels[i]).into()
                } else {
                    Arc::from("")
                }
            });
            look::report(w, sample, "Accepted measurements", move |w| {
                let [v, d] = w.get(accepted);
                let label = if pt {
                    "Valores aceitos"
                } else {
                    "Accepted values"
                };
                format!("{label} · {v} V · {d} s").into()
            });
        });
    });
}

fn actions(w: &mut World, sample: NodeIdx, pt: Signal<bool>) {
    let pending = w.signal(false);
    let count = w.signal(0u32);
    let cancelled = w.signal(false);
    w.effect(move |w| {
        let pt = w.get(pt);
        w.untrack(|w| {
            let row = look::wrap_row(w, sample);
            let name = if pt {
                "Adicionar amostra"
            } else {
                "Add sample"
            };
            let add = look::guarded_button(w, row, name, pending, move |w| {
                w.set(cancelled, false);
                w.set(pending, true);
            });
            w.effect(move |w| {
                if !w.get(pending) {
                    return;
                }
                w.untrack(|w| {
                    let confirm = if pt { "Confirmar" } else { "Confirm" };
                    let cancel = if pt { "Cancelar" } else { "Cancel" };
                    look::button(w, row, confirm, move |w| {
                        if w.peek(pending) == Some(true) {
                            let next = w.peek(count).unwrap_or_default() + 1;
                            w.set(count, next);
                            w.set(pending, false);
                            w.set_focus(Some(add));
                        }
                    });
                    icon::icon_button(w, row, Icon::Close, cancel, move |w| {
                        w.set(cancelled, true);
                        w.set(pending, false);
                        w.set_focus(Some(add));
                    });
                });
            });
            look::status(w, sample, "Example action status", move |w| {
                let n = w.get(count);
                let state = match (w.get(pending), w.get(cancelled), n, pt) {
                    (true, _, _, true) => "Aguardando confirmação",
                    (true, _, _, false) => "Awaiting confirmation",
                    (_, true, _, true) => "Cancelado",
                    (_, true, _, false) => "Cancelled",
                    (_, _, 0, true) => "Pronto",
                    (_, _, 0, false) => "Ready",
                    (_, _, _, true) => "Amostra adicionada",
                    (_, _, _, false) => "Sample added",
                };
                let noun = if pt { "Amostras" } else { "Samples" };
                format!("{state} · {noun} {n}").into()
            });
        });
    });
}

fn readout(w: &mut World, sample: NodeIdx, pt: Signal<bool>) {
    let n = look::value_label(
        w,
        sample,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::BODY,
        look::INK,
        "Example result",
        move |w| {
            Arc::from(if w.get(pt) {
                "São Paulo · medição concluída ✅\n5 V durante 5 s\nTemperatura média de 23,5 °C"
            } else {
                "São Paulo · measurement complete ✅\n5 V for 5 s\nMean temperature of 23.5 °C"
            })
        },
    );
    look::copyable_output(w, n);
}
