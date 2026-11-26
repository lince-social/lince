//! Field ids of Record rows: the names today's queries return, as the numbers Content binds to.
//!
//! **Interim** (DECISIONS.md P-04): fixed ids for the Record fields of today's Protein, until the
//! backend boundary names fields itself. A Record's `uid` is not a field: it becomes the row's
//! Record id.

use crate::bus::FieldId;

/// Every known field: its id and the name today's rows use.
pub const FIELDS: [(FieldId, &str); 54] = [
    (1, "head"),
    (2, "body"),
    (3, "quantity"),
    (4, "kind"),
    (5, "slug"),
    (6, "concept"),
    (7, "unit"),
    (8, "place"),
    (9, "organ"),
    (10, "start_date"),
    (11, "due_date"),
    (12, "created_at"),
    (13, "updated_at"),
    (14, "revision"),
    (15, "assertions"),
    // From includes.
    (16, "links"),
    (17, "extension"),
    // The boards' rows (`lince_tools_boards::FIELDS`), as the adapter answers their queries: the
    // notice log, assertions, completions, the calendar, threads and messages.
    (18, "source"),
    (19, "message"),
    (20, "occurrences"),
    (21, "last_seen"),
    (22, "predicate"),
    (23, "predicate_id"),
    (24, "target"),
    (25, "address"),
    (26, "amount"),
    (27, "unit_name"),
    (28, "role"),
    (29, "name"),
    (30, "original_name"),
    (31, "concept_id"),
    (32, "origin"),
    (33, "source_record"),
    (34, "author_name"),
    (35, "message_state"),
    // The ontology's rows (Boards' commit 4cdb1239): Linguas, concepts, terms (agreed with `main`
    // as the same one-off exception as 18–35, 26 November).
    (36, "visibility"),
    (37, "concept_count"),
    (38, "organ_count"),
    (39, "permanent"),
    (40, "parents"),
    (41, "linguas"),
    (42, "language"),
    (43, "preferred"),
    (44, "personal"),
    // A concept's definition versions.
    (45, "definition"),
    // Sand packages, as the Organ's component library reads them (rows also use `name`, `kind`
    // and `origin`): the catalogue and one package's manifest.
    (46, "author"),
    (47, "execution"),
    (48, "public"),
    (49, "origin_verified"),
    (50, "version"),
    (51, "licenses"),
    (52, "credits"),
    (53, "permissions"),
    (54, "payload"),
];

pub const HEAD: FieldId = 1;
pub const BODY: FieldId = 2;
pub const QUANTITY: FieldId = 3;
pub const SLUG: FieldId = 5;
pub const START_DATE: FieldId = 10;
pub const DUE_DATE: FieldId = 11;
pub const LINKS: FieldId = 16;

/// The id of a field name.
pub fn id(name: &str) -> Option<FieldId> {
    FIELDS.iter().find(|(_, n)| *n == name).map(|(id, _)| *id)
}

/// The name of a field id.
pub fn name(id: FieldId) -> Option<&'static str> {
    FIELDS.iter().find(|(i, _)| *i == id).map(|(_, n)| *n)
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_and_names_agree() {
        for (id, name) in super::FIELDS {
            assert_eq!(super::id(name), Some(id));
            assert_eq!(super::name(id), Some(name));
        }
        assert_eq!(super::id("uid"), None, "the uid is the Record id, not a field");
    }

    #[test]
    fn every_board_field_has_an_id() {
        for name in lince_tools_boards::FIELDS {
            assert!(super::id(name).is_some(), "{name}");
        }
    }

    #[test]
    fn names_are_unique_and_ids_dense() {
        let mut names: Vec<&str> = super::FIELDS.iter().map(|(_, n)| *n).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), super::FIELDS.len(), "every name once");
        for (i, (id, _)) in super::FIELDS.iter().enumerate() {
            assert_eq!(*id as usize, i + 1, "ids run 1, 2, 3… without gaps");
        }
    }
}
