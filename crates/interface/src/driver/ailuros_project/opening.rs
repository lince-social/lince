//! A granted `.ailuros` the builder already chose to open as a project (01-project: the explorer
//! and the drop reach the same Open action).
//!
//! The drop chooser asks "Open as Ailuros project" before anything is placed. Once that choice is
//! made, asking it again in the Castle would make a drop a different action from **Open**. So the
//! Castle placed for it starts with the granted place as its *source*, not as an offer: on mount it
//! passes that grant to the Program through [`super::open_granted`], exactly as **Open** does after
//! the picker answers and as a reopened workspace does, and the bounded reader validates the bytes
//! before anything opens. A Castle placed from the explorer, where no choice was made yet, starts
//! with [`super::offered`] instead and asks first.

use lince_scene::{Text, Value};

use super::{KEY, Kept};

/// The settings a Castle placed for a granted `.ailuros` that the builder chose to open as a
/// project starts with: the place as the grant it opens through, and the file's name.
pub fn chosen(place: &str, name: &str) -> Vec<(Text, Value)> {
    let kept = Kept {
        source: Some(place.to_owned()),
        name: Some(name.to_owned()),
        ..Kept::default()
    };
    serde_json::to_string(&kept)
        .ok()
        .map(|text| vec![(KEY.into(), Value::Text(text.into()))])
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::super::{kept_of, offered};
    use super::*;

    /// A chosen place is kept as the grant the Castle opens through on mount, and nothing is left
    /// offered: the choice is not asked twice. An offered place is the other way round.
    #[test]
    fn a_chosen_project_opens_through_its_grant_and_an_offered_one_asks_first() {
        let place = "file:0123456789abcdef0123456789abcdef/Head.ailuros";
        let (pending, name, source) = kept_of(&chosen(place, "Head.ailuros"));
        assert_eq!(source.as_deref(), Some(place));
        assert_eq!(pending, None);
        assert_eq!(name.as_deref(), Some("Head.ailuros"));
        let (pending, _, source) = kept_of(&offered(place, "Head.ailuros"));
        assert_eq!(pending.as_deref(), Some(place));
        assert_eq!(source, None);
    }

    /// What a view keeps of its selection reads back whole, an occurrence path and a scene id
    /// included, and a selection kept in the older form by settings written before still reads.
    #[test]
    fn a_kept_selection_reads_back_in_full_and_an_older_one_still_reads() {
        use lince_ailuros_project::ProjectId;
        use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
        use lince_scene::ids::SlotId;

        let project = ProjectId("Head".to_owned());
        let inside = ObjectRef::new(
            project.clone(),
            vec![SlotId::generate()],
            Discipline::Assembly,
            ObjectKey::Placement(SlotId::generate()),
        )
        .expect("a reference inside a composition");
        let text = inside.to_text();
        assert_eq!(super::super::remembered(Some(&text), None), Some(Ok(inside)));

        let older = r#"{"selection":{"project":"Head","discipline":"electronics","kind":"source","parts":[["path","electronics/Head.kicad_sch"]]}}"#;
        let kept = Kept::read(&[(KEY.into(), Value::Text(older.into()))]);
        let sheet = ObjectRef::source(&project, "electronics/Head.kicad_sch").expect("a source");
        assert_eq!(
            super::super::remembered(kept.selected.as_deref(), kept.selection.as_ref()),
            Some(Ok(sheet))
        );
        assert_eq!(super::super::remembered(None, None), None);
    }
}
