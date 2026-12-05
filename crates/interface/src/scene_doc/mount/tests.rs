//! Stage 022's completion checks through the section's actions, on a store in a scratch folder.

use super::*;
use lince_scene::Pid;

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lince-mount-{name}-{}-{}",
        std::process::id(),
        Pid::generate()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn act(s: &mut State, dir: &Path, action: view::Action) -> Result<String, String> {
    run(s, &action, dir)
}

fn texts<const N: usize>(values: &[Arc<str>; N]) -> [&str; N] {
    std::array::from_fn(|i| &*values[i])
}

fn sand_at(s: &State) -> [String; 3] {
    let v = view(s);
    let at = v.sand.expect("the Sand stands somewhere");
    std::array::from_fn(|i| at[i].to_string())
}

/// Completion check 1: the Sand mounted on the wall's face and moved along it, the wall turned
/// (the Sand turned with it), the store reopened with the same local attachment; the wall
/// removed (the Sand waits at its last pose, also after a reopen), a new wall put where it stood
/// and the mount repaired from the retained pose, back at its place on the face.
#[test]
fn a_mounted_sand_turns_with_its_wall_reopens_and_is_repaired_from_its_retained_pose() {
    let dir = scratch("check-1");
    let mut s = State::default();
    assert_eq!(
        act(&mut s, &dir, view::Action::Reopen),
        Err(view::NOTHING_TO_REOPEN.to_string())
    );
    assert_eq!(
        act(&mut s, &dir, view::Action::Mount),
        Err(view::NO_STORE.to_string())
    );
    assert_eq!(
        act(&mut s, &dir, view::Action::Open),
        Ok(view::READY.to_string())
    );
    let v = view(&s);
    let store = v.store.clone().expect("open");
    assert_eq!(
        (store.placements, store.triangles, store.triangulation),
        (2, 12, 1)
    );
    assert!(v.mount.is_none());
    assert!(v.wall);
    assert_eq!(&*v.wall_turn, "0");
    assert_eq!(sand_at(&s), ["0.3", "1.2", "-1.94"]);
    assert!(v.content.is_some(), "the Sand shows its Record");

    assert_eq!(
        act(&mut s, &dir, view::Action::Mount),
        Ok(view::mounted("Front", "Wall 1"))
    );
    let m = view(&s).mount.expect("mounted");
    assert_eq!((&*m.support, &*m.face), ("Wall 1", "Front"));
    assert_eq!(texts(&m.at), ["0.3", "0.2"]);
    assert_eq!((&*m.offset, &*m.side, &*m.turn), ("0.01", "front", "0"));
    assert_eq!(m.revision, 1);
    assert!(m.attached);
    assert_eq!(
        sand_at(&s),
        ["0.3", "1.2", "-1.94"],
        "it stays where it stood"
    );
    assert_eq!(
        act(&mut s, &dir, view::Action::Mount),
        Err(view::ALREADY_MOUNTED.to_string())
    );

    let place = |x: &str| view::Action::Place {
        at: [x.into(), "0.2".into()],
        offset: "0.01".into(),
        turn: "0".into(),
    };
    assert_eq!(
        act(&mut s, &dir, place("0.5")),
        Ok(view::PLACED.to_string())
    );
    assert_eq!(sand_at(&s), ["0.5", "1.2", "-1.94"]);
    assert_eq!(
        act(&mut s, &dir, place("1.5")),
        Err(view::OFF_THE_FACE.to_string()),
        "beyond the face's edge"
    );
    assert_eq!(
        act(&mut s, &dir, place("x")),
        Err(view::NOT_A_NUMBER.to_string())
    );

    assert_eq!(
        act(
            &mut s,
            &dir,
            view::Action::TurnWall {
                degrees: "90".into()
            }
        ),
        Ok(view::TURNED.to_string())
    );
    let v = view(&s);
    assert_eq!(&*v.wall_turn, "90");
    assert_eq!(texts(&v.mount.clone().expect("mounted").at), ["0.5", "0.2"]);
    assert_eq!(sand_at(&s), ["0.06", "1.2", "-2.5"], "carried by the wall");

    let reopened = act(&mut s, &dir, view::Action::Reopen).expect("reopened");
    assert_eq!(reopened, view::reopened_attached("Front", "Wall 1"));
    let m = view(&s).mount.expect("mounted");
    assert!(m.attached);
    assert_eq!(texts(&m.at), ["0.5", "0.2"]);
    assert_eq!(sand_at(&s), ["0.06", "1.2", "-2.5"]);

    assert_eq!(
        act(&mut s, &dir, view::Action::Remove),
        Ok(view::REMOVED.to_string())
    );
    let v = view(&s);
    assert!(!v.wall);
    let m = v.mount.expect("still mounted");
    assert!(!m.attached);
    assert_eq!(&*m.support, "removed");
    assert_eq!(m.reason.as_deref(), Some("the support was removed"));
    assert_eq!(texts(&m.retained), ["0.06", "1.2", "-2.5"]);
    assert_eq!(sand_at(&s), ["0.06", "1.2", "-2.5"], "at its last pose");
    assert_eq!(
        act(&mut s, &dir, view::Action::Repair),
        Err(view::NO_WALL.to_string())
    );

    assert_eq!(
        act(&mut s, &dir, view::Action::Reopen),
        Ok(view::REOPENED_WAITING.to_string())
    );
    assert_eq!(sand_at(&s), ["0.06", "1.2", "-2.5"]);
    assert_eq!(
        act(&mut s, &dir, view::Action::PutBack),
        Ok(view::PUT_BACK_DONE.to_string())
    );
    assert_eq!(&*view(&s).wall_turn, "90", "where the removed wall stood");
    assert_eq!(
        act(&mut s, &dir, view::Action::Repair),
        Ok(view::repaired("Front", "Wall 1"))
    );
    let m = view(&s).mount.expect("mounted");
    assert!(m.attached);
    assert_eq!(texts(&m.at), ["0.5", "0.2"]);
    assert_eq!((&*m.offset, &*m.turn), ("0.01", "0"));
    assert_eq!(sand_at(&s), ["0.06", "1.2", "-2.5"]);

    // Undone, the mount waits again; reopened after a redo, it is attached.
    assert_eq!(
        act(&mut s, &dir, view::Action::Undo),
        Ok(view::UNDONE.to_string())
    );
    assert!(!view(&s).mount.expect("mounted").attached);
    assert_eq!(
        act(&mut s, &dir, view::Action::Redo),
        Ok(view::REDONE.to_string())
    );
    assert_eq!(
        act(&mut s, &dir, view::Action::Reopen),
        Ok(view::reopened_attached("Front", "Wall 1"))
    );
    drop(s);
    std::fs::remove_dir_all(&dir).expect("removed");
}

/// Completion check 2: the wall triangulated again, twice: the mount keeps its place on the face
/// and the Sand where it was, the source revision following the surface's.
#[test]
fn a_retriangulated_wall_keeps_the_sand_at_its_place_on_the_face() {
    let dir = scratch("check-2");
    let mut s = State::default();
    act(&mut s, &dir, view::Action::Open).expect("opened");
    act(&mut s, &dir, view::Action::Mount).expect("mounted");
    act(
        &mut s,
        &dir,
        view::Action::TurnWall {
            degrees: "30".into(),
        },
    )
    .expect("turned");
    let before = sand_at(&s);
    assert_eq!(
        act(&mut s, &dir, view::Action::Retriangulate),
        Ok(view::retriangulated(12, 192, "Front"))
    );
    let v = view(&s);
    let store = v.store.clone().expect("open");
    assert_eq!((store.triangles, store.triangulation), (192, 2));
    let m = v.mount.expect("mounted");
    assert_eq!(m.revision, 2);
    assert_eq!(texts(&m.at), ["0.3", "0.2"]);
    assert_eq!(sand_at(&s), before);
    assert_eq!(
        act(&mut s, &dir, view::Action::Retriangulate),
        Ok(view::retriangulated(192, 108, "Front"))
    );
    assert_eq!(sand_at(&s), before);
    // Reopened, the surface is the same triangulation.
    act(&mut s, &dir, view::Action::Reopen).expect("reopened");
    let v = view(&s);
    assert_eq!(v.store.expect("open").triangles, 108);
    assert_eq!(v.mount.expect("mounted").revision, 3);
    assert_eq!(sand_at(&s), before);
    drop(s);
    std::fs::remove_dir_all(&dir).expect("removed");
}
