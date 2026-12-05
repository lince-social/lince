use super::*;
use crate::mesh::{Mesh, reorder_faces, split_face};
use crate::products::tests::globe;

/// INC.W01, third check: a mesh reordered, then one face split, through operators; a named
/// selection follows the returned maps, and the split face reports the policy its selector
/// declared.
#[test]
fn a_named_selection_follows_a_reorder_and_a_split() {
    let mesh = globe();
    let faces = mesh.triangles.len();
    assert_eq!(faces, 960);
    let chosen: Bitmap = [3u32, 17, 400].into_iter().collect();
    let mut follow = NamedSelection::new("window rim", chosen.clone(), OnSplit::Follow);
    let mut strict = NamedSelection::new("window rim, strict", chosen.clone(), OnSplit::Repair);

    let order: Vec<usize> = (0..faces).rev().collect();
    let reordered = reorder_faces(&mesh, &order).expect("a permutation");
    assert_eq!(reordered.result.triangles[0], mesh.triangles[faces - 1]);
    assert_eq!(reordered.result.face(17), Some(faces - 1 - 17));
    for selection in [&mut follow, &mut strict] {
        let report = selection.carry(&reordered.map);
        assert!(
            report
                .iter()
                .all(|row| row.change == Some(Change::Unchanged))
        );
        assert_eq!(selection.members(), &chosen);
        assert_eq!(selection.state(), &State::Resolved);
    }

    let split = split_face(&reordered.result, 17).expect("face 17 exists");
    assert_eq!(split.result.triangles.len(), faces + 2);
    assert_eq!(split.map.change(17), Some(Change::Split));
    assert_eq!(split.map.change(3), Some(Change::Unchanged));
    let pieces = split.map.image(17).expect("an image").targets.clone();
    assert_eq!(pieces, [960, 961, 962]);

    let report = follow.carry(&split.map);
    let row = report.iter().find(|row| row.element == 17).expect("a row");
    assert_eq!(row.policy, Some(OnSplit::Follow));
    assert_eq!(row.now, pieces);
    assert_eq!(follow.state(), &State::Resolved);
    let expected: Bitmap = [3u32, 400, 960, 961, 962].into_iter().collect();
    assert_eq!(follow.members(), &expected);
    for id in follow.members().iter() {
        assert!(split.result.face(id).is_some(), "face {id} exists");
    }

    let report = strict.carry(&split.map);
    let row = report.iter().find(|row| row.element == 17).expect("a row");
    assert_eq!(row.policy, Some(OnSplit::Repair));
    assert_eq!(strict.members(), &chosen, "the last resolved members stay");
    assert_eq!(
        strict.state(),
        &State::NeedsRepair(vec![Problem {
            element: 17,
            change: Some(Change::Split)
        }])
    );
}

#[test]
fn the_seven_changes_follow_from_the_map() {
    let mut map = ElementMap::new();
    map.keep(1);
    map.modify(2, 2);
    map.split(3, &[30, 31]);
    map.merge(&[4, 5], 40);
    map.remove(6);
    map.ambiguous(7, &[70, 71]);
    map.generate(80);
    assert_eq!(map.change(1), Some(Change::Unchanged));
    assert_eq!(map.change(2), Some(Change::Modified));
    assert_eq!(map.change(3), Some(Change::Split));
    assert_eq!(map.change(4), Some(Change::Merged));
    assert_eq!(map.change(5), Some(Change::Merged));
    assert_eq!(map.change(6), Some(Change::Removed));
    assert_eq!(map.change(7), Some(Change::Ambiguous));
    assert_eq!(map.generated(), [80]);
    assert_eq!(map.change(9), None);
}

/// An absent or ambiguous image marks the selection for repair and keeps its last members.
#[test]
fn an_absent_or_ambiguous_image_blocks_and_keeps_the_last_members() {
    let members: Bitmap = [1u32, 2].into_iter().collect();
    let mut selection = NamedSelection::new("pads", members.clone(), OnSplit::Follow);
    let mut map = ElementMap::new();
    map.keep(1);
    selection.carry(&map);
    assert_eq!(selection.members(), &members);
    assert_eq!(
        selection.state(),
        &State::NeedsRepair(vec![Problem {
            element: 2,
            change: None
        }])
    );

    let mut selection = NamedSelection::new("pads", members.clone(), OnSplit::Follow);
    let mut map = ElementMap::new();
    map.keep(1);
    map.ambiguous(2, &[5, 6]);
    selection.carry(&map);
    assert_eq!(selection.members(), &members);
    assert!(
        matches!(selection.state(), State::NeedsRepair(problems) if problems[0].change == Some(Change::Ambiguous))
    );
}

#[test]
fn maps_compose_through_two_operators() {
    let mesh = Mesh::new(
        vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
        ],
        vec![[0, 1, 2], [1, 3, 2]],
    );
    let reordered = reorder_faces(&mesh, &[1, 0]).expect("a permutation");
    let split = split_face(&reordered.result, 0).expect("face 0");
    let both = reordered.map.then(&split.map);
    assert_eq!(both.change(0), Some(Change::Split));
    assert_eq!(both.change(1), Some(Change::Unchanged));
    assert_eq!(
        both.image(0).map(|image| image.targets.clone()),
        Some(vec![2, 3, 4])
    );
}
