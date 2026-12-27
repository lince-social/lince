use lince_components::{Components, Kind};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::rows::{NodeIdx, Role};
use lince_content::text::keys::keysym;
use lince_controls::theme::{ColorScheme, ThemeSettings, TokenOverrides, table};
use lince_wire::{Lod, Mods, UiEvent};

fn setup() -> StageDouble {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (content, block) = headless_content(fonts).unwrap();
    let mut d = StageDouble::new(content, block, [1600., 1000.]);
    let components = Components::install(d.w());
    components.declare(d.w(), 1, "Catwalk", Kind::Catwalk);
    d.place(1, [0., 0.], [556., 474.], Lod::Live);
    d.pump();
    d.attach();
    d
}

fn tile(d: &StageDouble, row: usize, col: usize) -> NodeIdx {
    d.find(Role::Button, &format!("Row {row}, column {col}"))
        .unwrap()
}

fn point(d: &StageDouble, node: NodeIdx) -> [f32; 2] {
    let [x, y, w, h] = d.node_rect(node).unwrap();
    [x + w / 2., y + h / 2.]
}

fn face(d: &StageDouble, n: NodeIdx) -> &str {
    d.c.w.rows.semantics[&n].value.as_deref().unwrap()
}

fn remaining(d: &StageDouble) -> i32 {
    let count = d.find(Role::Label, "Mines remaining").unwrap();
    d.c.w.text_of(count).unwrap().parse().unwrap()
}

fn space(d: &mut StageDouble, pressed: bool, repeat: bool) {
    d.send(UiEvent::Key {
        item: 1,
        keysym: keysym::SPACE,
        code: 57,
        seq: 10,
        pressed,
        repeat,
        mods: Mods(0),
        text: None,
        time: 0,
    });
    d.pump();
}

#[test]
fn holding_space_toggles_once_per_visit_and_stops_on_release_or_blur() {
    let mut d = setup();
    d.click(Role::Button, "Reset").unwrap();
    let (a, b) = (tile(&d, 1, 1), tile(&d, 1, 2));
    let (left, right) = (point(&d, a), point(&d, b));
    d.hover(Some(left));
    space(&mut d, true, false);
    let [x, y, _, _] = d.node_rect(a).unwrap();
    for _ in 0..5 {
        space(&mut d, true, true);
        d.hover(Some([x + 0.25, y + 0.25]));
        d.hover(Some(left));
        assert_eq!(face(&d, a), "Flagged");
    }
    d.hover(Some(right));
    assert_eq!(face(&d, b), "Flagged");
    assert_eq!(remaining(&d), 40);
    d.hover(Some(left));
    assert_eq!(face(&d, a), "Covered");
    space(&mut d, false, false);
    d.hover(Some(right));
    assert_eq!(face(&d, b), "Flagged");
    space(&mut d, true, false);
    assert_eq!(face(&d, b), "Covered");
    d.send(UiEvent::Focus {
        item: 1,
        gained: false,
        by_keyboard: false,
    });
    d.pump();
    d.hover(Some(left));
    assert_eq!(face(&d, a), "Covered");
    assert!(d.click_at(left));
    assert_eq!(face(&d, a), "Empty");
    d.hover(Some(right));
    assert!(matches!(face(&d, b), "Empty" | "1" | "2"));
}

#[test]
fn holding_space_clears_a_number_on_entry_once_its_flags_match() {
    let mut d = setup();
    d.resize(1, [106., 144.]);
    d.pump();
    let centre = tile(&d, 2, 2);
    let top = tile(&d, 1, 2);
    let right = tile(&d, 2, 3);
    let corner = tile(&d, 1, 1);
    fastrand::seed(2);
    assert!(d.click_at(point(&d, centre)));
    assert_eq!(face(&d, centre), "2");

    d.hover(Some(point(&d, top)));
    space(&mut d, true, false);
    d.hover(Some(point(&d, centre)));
    assert_eq!(face(&d, corner), "Covered");
    d.hover(Some(point(&d, right)));
    assert_eq!(face(&d, corner), "Covered");
    d.hover(Some(point(&d, centre)));
    assert_eq!(face(&d, corner), "1");
    assert!(d.find(Role::Label, "Won").is_some());
}

#[test]
fn toolbar_keeps_stats_and_actions_separate_above_the_board() {
    let mut d = setup();
    for width in [556., 384., 342., 256., 196., 556.] {
        d.resize(1, [width, 254.]);
        d.pump();
        let top = d.node_rect(tile(&d, 1, 1)).unwrap()[1];
        let mut end = 0.;
        for (role, name) in [
            (Role::Label, "Mines remaining"),
            (Role::Label, "Elapsed time"),
            (Role::Button, "Hint"),
            (Role::Button, "Reset"),
        ] {
            let node = d.find(role, name).unwrap();
            let [x, y, w, h] = d.node_rect(node).unwrap();
            assert!(x >= end && x + w <= width, "{name} at {width}");
            assert!(w > 0. && h > 0. && y >= 0. && y + h <= top);
            end = x + w;
        }
        d.click(Role::Button, "Hint").unwrap();
        d.click(Role::Button, "Reset").unwrap();
        assert_eq!(face(&d, tile(&d, 1, 1)), "Covered");
    }
}

#[test]
fn resize_changes_the_grid_only_before_play_and_reset_adopts_the_new_size() {
    let mut d = setup();
    let side = |d: &StageDouble| d.node_rect(tile(d, 1, 1)).unwrap()[2];
    assert_eq!(remaining(&d), 42);
    assert_eq!(side(&d), 30.);
    d.resize(1, [376., 354.]);
    d.pump();
    assert_eq!(remaining(&d), 20);
    assert_eq!(side(&d), 30.);
    assert!(d.find(Role::Button, "Row 11, column 1").is_none());
    d.click(Role::Button, "Reset").unwrap();
    let last = tile(&d, 10, 12);
    d.hover(Some(point(&d, last)));
    space(&mut d, true, false);
    space(&mut d, false, false);
    for (size, expected) in [([736., 654.], 60.), ([256., 254.], 20.)] {
        d.resize(1, size);
        d.pump();
        assert_eq!(side(&d), expected);
        assert_eq!(tile(&d, 10, 12), last);
        assert_eq!(face(&d, last), "Flagged");
        assert_eq!(remaining(&d), 19);
        assert!(d.visible(last));
    }
    d.click(Role::Button, "Reset").unwrap();
    assert_eq!(side(&d), 30.);
    assert_eq!(remaining(&d), 8);
    assert_eq!(face(&d, tile(&d, 6, 8)), "Covered");
    assert!(d.find(Role::Button, "Row 7, column 1").is_none());
}

#[test]
fn hints_open_safe_squares_and_theme_switches_restyle_the_same_match() {
    let mut d = setup();
    let centre = tile(&d, 8, 10);
    let neighbour = tile(&d, 8, 9);
    d.click(Role::Button, "Reset").unwrap();
    d.hover(Some(point(&d, neighbour)));
    space(&mut d, true, false);
    space(&mut d, false, false);
    let fill = |d: &StageDouble| d.c.w.styles.v(d.c.w.rows.vstyle[centre as usize]).fill;
    let covered = fill(&d);
    d.click(Role::Button, "Hint").unwrap();
    assert_eq!(face(&d, centre), "Empty");
    let open = fill(&d);
    assert_ne!(open, covered);
    for scheme in [
        ColorScheme::Light,
        ColorScheme::ComfyPink,
        ColorScheme::Moss,
    ] {
        d.w().set_theme(table(
            &ThemeSettings {
                scheme,
                ..Default::default()
            },
            None,
            &TokenOverrides::default(),
        ));
        d.pump();
        assert_ne!(fill(&d), open);
        let visual = d.c.w.styles.v(d.c.w.rows.vstyle[centre as usize]);
        let [_, _, width, height] = d.node_rect(centre).unwrap();
        assert_eq!(width, height);
        assert!(visual.radius <= width / 4.);
        assert_eq!(face(&d, centre), "Empty");
        assert_eq!(remaining(&d), 41);
        assert_eq!(face(&d, neighbour), "Flagged");
    }
    d.click(Role::Button, "Reset").unwrap();
    assert_eq!(face(&d, tile(&d, 8, 10)), "Covered");
    let time = d.find(Role::Label, "Elapsed time").unwrap();
    assert_eq!(&*d.c.w.text_of(time).unwrap(), "00:00");
}

#[test]
fn arrows_revisit_flags_and_winning_replaces_hint_until_reset() {
    let mut d = setup();
    d.resize(1, [256., 174.]);
    d.pump();
    d.click(Role::Button, "Reset").unwrap();
    let start = tile(&d, 1, 1);
    d.hover(Some(point(&d, start)));
    space(&mut d, true, false);
    d.press(keysym::LEFT);
    assert_eq!(face(&d, start), "Flagged");
    d.press(keysym::RIGHT);
    assert_eq!(face(&d, tile(&d, 1, 2)), "Flagged");
    d.press(keysym::LEFT);
    assert_eq!(face(&d, start), "Covered");
    space(&mut d, false, false);
    d.press(keysym::RETURN);
    assert_eq!(face(&d, start), "Empty");
    assert!(d.c.w.next_timer().is_some());
    for _ in 0..32 {
        if d.find(Role::Button, "Hint").is_none() {
            break;
        }
        d.click(Role::Button, "Hint").unwrap();
    }
    assert!(d.find(Role::Label, "Won").is_some());
    assert_eq!(remaining(&d), 0);
    assert!(d.c.w.next_timer().is_none());
    d.click(Role::Button, "Reset").unwrap();
    assert!(d.find(Role::Button, "Hint").is_some());
    assert_eq!(face(&d, start), "Covered");
}
