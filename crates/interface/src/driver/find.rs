use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use lince_content::jobs::Poster;
use lince_content::rows::{NIL, NodeIdx, Role};
use lince_content::style::Overflow;
use lince_content::world::World;

use super::case::Target;

const ANSWER: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub struct Found {
    pub role: Role,
    pub name: Arc<str>,
    pub value: Option<Arc<str>>,
    pub item: u32,
    pub item_title: Arc<str>,
    pub node: NodeIdx,
    pub button_binding: Option<u32>,
    pub slot: u32,
    pub rect: [f32; 4],
    pub viewports: Vec<(u32, [f32; 4])>,
    pub focused: bool,
    pub ringed: bool,
    pub checked: Option<bool>,
    pub expanded: Option<bool>,
    pub selected: Option<bool>,
    pub disabled: bool,
}

pub fn ask<T: Send + 'static>(
    poster: &Poster,
    f: impl FnOnce(&mut World) -> T + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = mpsc::channel();
    poster.post(move |w: &mut World| {
        let _ = tx.send(f(w));
    });
    rx.recv_timeout(ANSWER)
        .map_err(|_| "the Content thread did not answer".to_string())
}

fn name_of(w: &World, n: NodeIdx) -> Option<Arc<str>> {
    let s = w.rows.semantics.get(&n)?;
    match s.role {
        Role::TextInput => s.name.clone(),
        _ => s.name.clone().or_else(|| w.text_of(n)),
    }
}

fn value_of(w: &World, n: NodeIdx) -> Option<Arc<str>> {
    let s = w.rows.semantics.get(&n)?;
    if s.role == Role::TextInput {
        return Some(if s.secret {
            Arc::from("")
        } else {
            Arc::from(w.field_text(n).unwrap_or(""))
        });
    }
    s.value.clone().or_else(|| w.text_of(n))
}

fn control(w: &World, n: NodeIdx, target: Option<&Target>) -> Option<Found> {
    let s = w.rows.semantics.get(&n)?;
    if target.and_then(|t| t.role).is_some_and(|role| role != s.role) {
        return None;
    }
    let name = name_of(w, n)?;
    if target.is_some_and(|t| !names(&t.name, &name)) {
        return None;
    }
    let (item, slot, rect) = w.region_of(n)?;
    let it = w.items.get(&item)?;
    if it.presentational || w.rows.root_of(n) != it.root {
        return None;
    }
    let mut viewports = Vec::new();
    let mut ancestor = w.rows.parent[n as usize];
    while target.is_some() && ancestor != NIL {
        if w.layout_of(ancestor).overflow != [Overflow::Visible; 2]
            && let Some((_, space, bounds)) = w.region_of(ancestor)
        {
            viewports.push((space, bounds));
        }
        ancestor = w.rows.parent[ancestor as usize];
    }
    Some(Found {
        role: s.role,
        name,
        value: value_of(w, n),
        item,
        item_title: it.title.clone(),
        node: n,
        button_binding: (s.role == Role::Button
            && !s.disabled
            && w.rows.handlers.get(&n).is_some_and(|h| h.click.is_some())
            && w.rows.children(n).next().is_none())
        .then(|| w.rows.ver[n as usize]),
        slot,
        rect,
        viewports,
        focused: w.focus == Some((item, n)),
        ringed: w.focus == Some((item, n))
            && (w.focus_by_keyboard || w.rows.handlers.get(&n).is_some_and(|h| h.focus_ring)),
        checked: s.checked,
        expanded: s.expanded,
        selected: s.selected,
        disabled: s.disabled,
    })
}

fn group(w: &World, item: u32) -> Option<Found> {
    let it = w.items.get(&item)?;
    if it.presentational {
        return None;
    }
    let (_, slot, rect) =
        w.region_of(it.root)
            .unwrap_or((item, 0, [0.0, 0.0, it.size[0], it.size[1]]));
    Some(Found {
        role: Role::Group,
        name: it.title.clone(),
        value: None,
        item,
        item_title: it.title.clone(),
        node: it.root,
        button_binding: None,
        slot,
        rect,
        viewports: Vec::new(),
        focused: w.focus.is_some_and(|f| f.0 == item),
        ringed: false,
        checked: None,
        expanded: None,
        selected: None,
        disabled: false,
    })
}

pub fn names(target: &str, name: &str) -> bool {
    let mut parts = target.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(last) = parts.next_back() else {
        return name == target;
    };
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    for middle in parts {
        match rest.find(middle) {
            Some(at) => rest = &rest[at + middle.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

pub fn look(w: &World, t: &Target) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    if matches!(t.role, None | Some(Role::Group)) {
        out.extend(
            w.items
                .values()
                .filter(|it| names(&t.name, &it.title))
                .filter_map(|it| group(w, it.id)),
        );
    }
    for &n in w.rows.semantics.keys() {
        if !w.rows.is_live(n) {
            continue;
        }
        let Some(found) = control(w, n, Some(t)) else { continue };
        if found.role == Role::Group
            && out
                .iter()
                .any(|o| o.item == found.item && o.node == found.node)
        {
            continue;
        }
        out.push(found);
    }
    if let Some(title) = &t.within {
        out.retain(|f| *f.item_title == **title);
    }
    out.sort_by_key(|f| (f.item, f.node));
    match t.nth {
        Some(n) => out.into_iter().nth(n - 1).into_iter().collect(),
        None => out,
    }
}

pub fn item_named(w: &World, title: &str) -> Option<u32> {
    w.items
        .values()
        .filter(|it| !it.presentational && &*it.title == title)
        .map(|it| it.id)
        .max()
}

fn tree_order(w: &World) -> (Vec<u32>, Vec<NodeIdx>) {
    let mut items: Vec<u32> = w
        .items
        .values()
        .filter(|it| !it.presentational)
        .map(|it| it.id)
        .collect();
    items.sort_unstable();
    let mut rows: Vec<NodeIdx> = w
        .rows
        .semantics
        .keys()
        .copied()
        .filter(|&n| w.rows.is_live(n))
        .collect();
    rows.sort_unstable();
    (items, rows)
}

pub fn hash_tree(w: &World, into: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    let (items, rows) = tree_order(w);
    for item in items {
        let Some(it) = w.items.get(&item) else { continue };
        (item, &it.title, it.size.map(f32::to_bits)).hash(into);
        for &n in rows.iter().filter(|&&n| w.rows.item[n as usize] == item) {
            let Some(f) = control(w, n, None) else { continue };
            let value = f.value.as_deref().filter(|v| **v != *f.name);
            let marks = (f.focused, f.disabled, f.checked == Some(true),
                f.expanded == Some(true), f.selected == Some(true));
            let bounds = f.rect.map(|v| v.round_ties_even().to_bits());
            (super::case::role_word(f.role), &f.name, value, marks, bounds, f.slot).hash(into);
        }
    }
}

pub fn tree(w: &World) -> String {
    let (items, rows) = tree_order(w);
    let mut out = String::new();
    for item in items {
        let Some(it) = w.items.get(&item) else {
            continue;
        };
        out.push_str(&format!(
            "item {item} “{}” {}x{}\n",
            it.title, it.size[0], it.size[1]
        ));
        for &n in rows.iter().filter(|&&n| w.rows.item[n as usize] == item) {
            let Some(f) = control(w, n, None) else { continue };
            let value = f
                .value
                .as_deref()
                .filter(|v| **v != *f.name)
                .map(|v| format!(" = “{v}”"))
                .unwrap_or_default();
            let marks: String = [
                (f.focused, " focused"),
                (f.disabled, " disabled"),
                (f.checked == Some(true), " checked"),
                (f.expanded == Some(true), " expanded"),
                (f.selected == Some(true), " selected"),
            ]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, m)| *m)
            .collect();
            out.push_str(&format!(
                "  {} “{}”{value}{marks} [{:.0} {:.0} {:.0} {:.0}] slot {}\n",
                super::case::role_word(f.role),
                f.name,
                f.rect[0],
                f.rect[1],
                f.rect[2],
                f.rect[3],
                f.slot
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::names;

    #[test]
    fn fiote_reduced_motion_lookup_ignores_the_detached_general_page() {
        use super::{Target, World, look, tree};
        use lince_content::harness::{StageDouble, headless_content};
        use lince_content::rows::{NodeKind, Role, Semantics};
        use lince_content::style::{LayoutStyle, Visual};
        use std::rc::Rc;

        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(c, block, [800., 480.]);
        let name = "Shader reduced motion: Off";
        stage.w().add_item(
            1,
            "Edit panel",
            Rc::new(move |w: &mut World, _, root| {
                for page in ["Customization", "General"] {
                    let body = w.node(root, NodeKind::Box, LayoutStyle::column(), Visual::NONE);
                    let button = w.node(
                        body,
                        NodeKind::Box,
                        LayoutStyle::default().fixed(180., 30.),
                        Visual::NONE,
                    );
                    w.semantics(
                        button,
                        Semantics {
                            role: Role::Button,
                            name: Some(name.into()),
                            value: Some(page.into()),
                            ..Default::default()
                        },
                    );
                }
            }),
        );
        stage.place(1, [0., 0.], [400., 300.], lince_wire::Lod::Live);
        stage.pump();
        let w = stage.w();
        let root = w.items[&1].root;
        let pages: Vec<_> = w.rows.children(root).collect();
        let target = Target {
            role: Some(Role::Button),
            name: name.into(),
            nth: None,
            within: Some("Edit panel".into()),
        };
        w.rows.detach(pages[1]);
        let shown = look(w, &target);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].value.as_deref(), Some("Customization"));
        assert_eq!(tree(w).matches(name).count(), 1);
        w.rows.detach(pages[0]);
        assert!(look(w, &target).is_empty());
        w.rows.append(root, pages[1]);
        let restored = look(w, &target);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].value.as_deref(), Some("General"));
    }

    #[test]
    fn a_filtered_lookup_keeps_tree_order_and_a_siblings_change_is_progress() {
        use super::{Target, World, hash_tree, look};
        use lince_content::harness::{StageDouble, headless_content};
        use lince_content::rows::{NodeKind, Role, Semantics};
        use lince_content::style::{LayoutStyle, Visual};
        use std::hash::{DefaultHasher, Hasher};
        use std::rc::Rc;
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(c, block, [800., 480.]);
        stage.w().add_item(1, "Bench", Rc::new(|w: &mut World, _, root| {
            for (role, value) in [(Role::Button, "A1"), (Role::Label, "A2"), (Role::Button, "A3")] {
                let node = w.node(root, NodeKind::Box, LayoutStyle::default().fixed(80., 32.), Visual::default());
                w.semantics(node, Semantics {
                    role, name: Some("Contact row".into()), value: Some(value.into()),
                    ..Default::default()
                });
            }
        }));
        stage.place(1, [0., 0.], [300., 200.], lince_wire::Lod::Live);
        stage.pump();
        let w = stage.w();
        let mut t = Target {
            role: Some(Role::Button), name: "Contact *".into(), nth: Some(2), within: Some("Bench".into()),
        };
        let matches = look(w, &t);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].value.as_deref(), Some("A3"));
        let sample = |w: &World| {
            let mut h = DefaultHasher::new();
            hash_tree(w, &mut h);
            h.finish()
        };
        let before = sample(w);
        t.role = Some(Role::Label);
        t.nth = None;
        let sibling = look(w, &t)[0].node;
        assert_eq!(before, sample(w));
        w.semantics(sibling, Semantics {
            role: Role::Label, name: Some("Contact row".into()), value: Some("B2".into()),
            ..Default::default()
        });
        assert_ne!(before, sample(w));
        t.within = Some("Other panel".into());
        assert!(look(w, &t).is_empty());
    }

    #[test]
    fn a_name_ending_in_a_star_names_by_its_beginning() {
        assert!(names("Placement *", "Placement slot_01M9"));
        assert!(names("Save scene", "Save scene"));
        assert!(!names("Save scene", "Save scene as"));
        assert!(!names("Placement *", "Selected slot_01M9"));
    }

    #[test]
    fn a_star_anywhere_stands_for_any_run_of_characters() {
        let target = "Second writer store: revision * · 0 entries · X 0 m and 0.5 m";
        assert!(names(
            target,
            "Second writer store: revision 2b90dc4e15a2 · 0 entries · X 0 m and 0.5 m"
        ));
        assert!(!names(
            target,
            "Second writer store: revision 2b90dc4e15a2 · 2 entries · X 0.1 m and 0.6 m"
        ));
        assert!(names("A * b * c", "A 1 b 2 c"));
        assert!(names("A*b", "Ab"));
        assert!(!names("A*A", "A"));
        assert!(!names("A * c", "A 1 c d"));
        assert!(names("*", "anything"));
    }
}
