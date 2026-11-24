//! Field ids of Record rows: the names today's queries return, as the numbers Content binds to.
//!
//! **Interim** (DECISIONS.md P-04): fixed ids for the Record fields of today's Protein, until the
//! backend boundary names fields itself. A Record's `uid` is not a field: it becomes the row's
//! Record id.

use crate::bus::FieldId;

/// Every known field: its id and the name today's rows use.
pub const FIELDS: [(FieldId, &str); 17] = [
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
}
