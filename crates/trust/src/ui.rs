//! The Trust Castle's panel: a status line, the acting Person, a row of sections of which one is
//! built at a time, and the Cell's newest result below it. Every control is an ordinary row; what
//! is typed and chosen lives in [`crate::state::State`], so a section built again starts from it.

use crate::form::{F, Scope, T};
use crate::runs::What;
use crate::state::{Page, SECTIONS, State};
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, INK};
use serde_json::Value as J;
use std::rc::Rc;
use std::sync::Arc;

pub type St = Rc<State>;

/// A wrapped line of plain text.
pub fn line(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    look::paragraph(w, parent, CAPTION, INK, s)
}

/// A wrapped note in the quiet colour.
pub fn note(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    look::paragraph(w, parent, CAPTION, INK, s)
}

/// A value as text: a string as it is, anything else as the Cell wrote it.
pub fn show(v: &J) -> String {
    match v {
        J::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn text<'a>(v: &'a J, or: &'a str) -> &'a str {
    v.as_str().unwrap_or(or)
}

/// A button that asks the Cell `what` with `arg`.
pub fn ask_button(
    w: &mut World,
    parent: NodeIdx,
    st: &St,
    caption: &str,
    what: What,
    arg: J,
) -> NodeIdx {
    let s = st.clone();
    look::button(w, parent, caption, move |w| s.ask(w, what, arg.clone()))
}

/// A button that opens Record `uid`.
pub fn record_button(w: &mut World, parent: NodeIdx, st: &St, caption: &str, uid: &str) -> NodeIdx {
    let (s, uid) = (st.clone(), Arc::<str>::from(uid));
    look::button(w, parent, caption, move |w| s.open_record(w, &uid))
}

/// A button that reads the caption of choice `f`'s state and moves to the next when pressed; a
/// switch of two says which state it is in (X3). A change of the draft.
pub fn choice(
    w: &mut World,
    parent: NodeIdx,
    st: &St,
    f: F,
    captions: &'static [&'static str],
) -> NodeIdx {
    choice_then(w, parent, st, f, captions, |_, _, _| {})
}

/// [`choice`], with what else a press changes (given the new state).
pub fn choice_then(
    w: &mut World,
    parent: NodeIdx,
    st: &St,
    f: F,
    captions: &'static [&'static str],
    then: impl Fn(&mut World, &St, usize) + 'static,
) -> NodeIdx {
    let sig = st.flag_signal(f);
    let n = captions.len().max(1);
    let s = st.clone();
    let b = look::toggle(
        w,
        parent,
        move |w| captions.get(w.get(sig) % n).copied().unwrap_or("").into(),
        move |w| {
            let next = (w.peek(sig).unwrap_or(0) + 1) % n;
            w.set(sig, next);
            then(w, &s, next);
            s.touch(w, true);
        },
    );
    if n == 2 {
        w.effect(move |w| {
            let on = w.get(sig) % 2 == 1;
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    checked: Some(on),
                    ..Default::default()
                },
            );
        });
    }
    b
}

/// A part of the panel that exists only while `shown` says so: `build` makes its rows, which go
/// when what `shown` gives changes (and are made again from the kept state).
pub fn part<K: PartialEq + Clone + 'static>(
    w: &mut World,
    parent: NodeIdx,
    mut shown: impl FnMut(&mut World) -> Option<K> + 'static,
    build: impl Fn(&mut World, NodeIdx, K) + 'static,
) -> NodeIdx {
    let slot = look::column(w, parent, 8.0);
    let what = w.memo(move |w| shown(w));
    w.effect(move |w| {
        let Some(v) = w.read(what) else { return };
        w.untrack(|w| build(w, slot, v));
    });
    slot
}

/// A part shown only to a Person who administers this Organ.
pub fn admin_part(
    w: &mut World,
    parent: NodeIdx,
    st: &St,
    build: impl Fn(&mut World, NodeIdx, &St) + 'static,
) {
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        parent,
        move |w| {
            w.with(s.context, |c| c["organ_admin"] == true)
                .then_some(())
        },
        move |w, p, ()| build(w, p, &s2),
    );
}

/// "Previous" and "Next" for page `at` of `total`.
pub fn pager(
    w: &mut World,
    parent: NodeIdx,
    st: &St,
    page: Page,
    at: usize,
    total: usize,
    previous: &str,
    next: &str,
) {
    if at > 0 {
        let s = st.clone();
        look::button(w, parent, previous, move |w| s.set_page(w, page, at - 1));
    }
    if at + 1 < total {
        let s = st.clone();
        look::button(w, parent, next, move |w| s.set_page(w, page, at + 1));
    }
}

/// Seconds since the Unix epoch as an RFC 3339 instant in UTC; "unavailable" for anything else.
pub fn at(v: &J) -> String {
    let Some(secs) = v.as_i64() else {
        return "unavailable".into();
    };
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}+00:00",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// The conditions of `scopes`, each with its controls; a condition's rows stay while others come
/// and go, so what is typed in one keeps its caret.
pub fn rules(w: &mut World, parent: NodeIdx, st: &St, scopes: &'static [Scope]) {
    let list = look::column(w, parent, 6.0);
    let (s, s2) = (st.clone(), st.clone());
    look::keyed(
        w,
        list,
        move |w| s.rules.ids(w, scopes),
        move |w, p, id| rule(w, p, &s2, *id),
    );
}

fn rule(w: &mut World, parent: NodeIdx, st: &St, id: u32) -> NodeIdx {
    let col = look::column(w, parent, 2.0);
    let Some((_, r)) = st.rules.get(id) else {
        return col;
    };
    let rev = st.rules.rev;
    let s = st.clone();
    look::value_label(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::SMALL,
        INK,
        "Condition",
        move |w| {
            let _ = w.get(rev);
            s.rules.get(id).map_or_else(
                || Arc::from(""),
                |(n, r)| {
                    format!(
                        "{} {} condition {n}",
                        r.scope.caption(),
                        if r.exclusion { "exclude" } else { "include" }
                    )
                    .into()
                },
            )
        },
    );
    let field =
        |w: &mut World, caption: &str, initial: &str, set: fn(&mut crate::form::Rule, String)| {
            w.label(
                col,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(CAPTION, INK),
                caption,
            );
            let f = look::input(
                w,
                col,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                caption,
                initial,
                4096,
            );
            let s = st.clone();
            let mut seen: Arc<str> = Arc::from(initial);
            w.effect(move |w| {
                let now: Arc<str> = w.field_value(f).map(|(t, _)| t).unwrap_or_default();
                if now != seen {
                    seen = now.clone();
                    s.rules.edit(id, |r| set(r, now.to_string()));
                    w.untrack(|w| s.touch(w, true));
                }
            });
        };
    let toggle = |w: &mut World,
                  caption: fn(&crate::form::Rule) -> &'static str,
                  change: fn(&mut crate::form::Rule)| {
        let (s, s2) = (st.clone(), st.clone());
        look::toggle(
            w,
            col,
            move |w| {
                let _ = w.get(rev);
                s.rules.get(id).map_or("", |(_, r)| caption(&r)).into()
            },
            move |w| s2.change_rule(w, id, change),
        );
    };
    field(
        w,
        "Typed identities (empty means any)",
        &r.identities,
        |r, v| r.identities = v,
    );
    toggle(
        w,
        |r| match r.known {
            1 => "Known contacts",
            2 => "Unknown contacts",
            _ => "Known or unknown contacts",
        },
        |r| r.known = (r.known + 1) % 3,
    );
    field(w, "Minimum Organ proximity (optional)", &r.lower, |r, v| {
        r.lower = v
    });
    toggle(
        w,
        |r| {
            if r.lower_inclusive {
                "Minimum included"
            } else {
                "Strictly above minimum"
            }
        },
        |r| r.lower_inclusive = !r.lower_inclusive,
    );
    field(w, "Maximum Organ proximity (optional)", &r.upper, |r, v| {
        r.upper = v
    });
    toggle(
        w,
        |r| {
            if r.upper_inclusive {
                "Maximum included"
            } else {
                "Strictly below maximum"
            }
        },
        |r| r.upper_inclusive = !r.upper_inclusive,
    );
    let s = st.clone();
    look::button(w, col, "Remove condition", move |w| s.remove_rule(w, id));
    col
}

/// Buttons that add a condition of a scope, including or excluding.
pub fn add_rules(w: &mut World, parent: NodeIdx, st: &St, buttons: &[(&str, Scope, bool)]) {
    for (caption, scope, exclusion) in buttons {
        let (s, scope, exclusion) = (st.clone(), *scope, *exclusion);
        look::button(w, parent, caption, move |w| s.add_rule(w, scope, exclusion));
    }
}

/// The castle's rows, as they were: the title, then one scrolling column: what contacts prove,
/// the status, the acting Person and reader, then every part in turn (contacts, paths, analysis,
/// asking around, Organ roots, sharing, custody, claims, recipes) and the Cell's newest result.
pub fn build(w: &mut World, root: NodeIdx, st: &St) {
    let col = look::frame(w, root, "Trust Castle");
    let frame = w.rows.parent[col as usize];
    w.set_visual(frame, look::sand_visual());
    let body = w.node(
        col,
        NodeKind::Scroll,
        look::column_layout()
            .h(Sizing::Fill(1.0))
            .gap(8.0)
            .scroll_y(),
        Visual::NONE,
    );
    line(
        w,
        body,
        "Signed contacts help explain permitted evidence paths. They do not prove reliability, independent people or physical delivery.",
    );
    let notice = st.notice;
    let n = w.bound_label(
        body,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(CAPTION, INK),
        move |w| w.get(notice),
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some("Trust status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    header(w, body, st);
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        body,
        move |w| Some(w.get(s.focus)),
        move |w, p, focus| match focus {
            Some(section) => crate::sections::build(w, p, &s2, section),
            None => {
                for section in 0..SECTIONS.len() {
                    let place = look::column(w, p, 8.0);
                    crate::sections::build(w, place, &s2, section);
                }
            }
        },
    );
    crate::results::build(w, body, st);
    st.bootstrap(w);
}

/// The panels' caption size.
pub const CAPTION: f32 = look::SMALL;

/// The question under way with its Stop, the identity choices, the reader and the two controls
/// that concern every part.
fn header(w: &mut World, col: NodeIdx, st: &St) {
    let head = look::column(w, col, 0.0);
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        head,
        move |w| w.get(s.pending).map(|(_, long)| long),
        move |w, p, long| {
            let row = look::wrap_row(w, p);
            let mut l = w.layout_of(row);
            l.padding[3] += 8.0;
            w.set_layout(row, l);
            let waiting = look::label(
                w,
                row,
                CAPTION,
                INK,
                if long {
                    "Working on the Cell… this may take a while"
                } else {
                    "Waiting for the Cell…"
                },
            );
            w.semantics(
                waiting,
                Semantics {
                    role: Role::Label,
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
            let s = s2.clone();
            look::button(w, row, look::tr(look::Tr::Stop), move |w| s.stop(w));
        },
    );
    ask_button(
        w,
        head,
        st,
        "Refresh identity choices",
        What::Context,
        J::Null,
    );
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        col,
        move |w| Some(w.get(s.context)),
        move |w, p, context| {
            let st = &s2;
            if context["person"].is_null() {
                st.texts.input(w, p, T::Person, "Acting Person");
                for profile in context["profiles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|profile| profile["kind"] == "person")
                    .take(16)
                {
                    let (s, uid) = (st.clone(), Arc::<str>::from(text(&profile["uid"], "")));
                    look::button(
                        w,
                        p,
                        &format!("Use {}", text(&profile["head"], "Person")),
                        move |w| s.choose_person(w, &uid),
                    );
                }
            } else {
                line(w, p, &format!("Acting Person: {}", st.person()));
            }
            if context["organ_admin"] == true {
                choice(
                    w,
                    p,
                    st,
                    F::AsOrgan,
                    &[
                        "Reader: Person grants",
                        "Reader: Organ grants (administration)",
                    ],
                );
            }
        },
    );
    let row = look::wrap_row(w, col);
    ask_button(
        w,
        row,
        st,
        "My retained disclosures",
        What::ListContacts,
        J::Null,
    );
    let s = st.clone();
    look::button(w, row, "Clear private results", move |w| {
        s.clear_scope(w);
        s.say(w, "Private results cleared");
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_instant_reads_as_rfc_3339() {
        assert_eq!(at(&json!(0)), "1970-01-01T00:00:00+00:00");
        assert_eq!(at(&json!(1_790_812_800)), "2026-10-01T00:00:00+00:00");
        assert_eq!(at(&json!(951_782_399)), "2000-02-28T23:59:59+00:00");
        assert_eq!(at(&json!(-1)), "1969-12-31T23:59:59+00:00");
        assert_eq!(at(&json!("soon")), "unavailable");
        assert_eq!(show(&json!("a")), "a");
        assert_eq!(show(&json!(3)), "3");
    }
}
