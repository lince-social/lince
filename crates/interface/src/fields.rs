//! Field ids of Record rows: the names today's queries return, as the numbers Content binds to.
//!
//! **Interim** (DECISIONS.md P-04): fixed ids for the Record fields of today's Protein, until the
//! backend boundary names fields itself. A Record's `uid` is not a field: it becomes the row's
//! Record id.

use crate::bus::FieldId;

/// Every known field: its id and the name today's rows use. Ids are ranges by owner, so tool
/// crates never collide (`main`, round 11): the Record fields 1–17, the boards' and the Organ
/// library's rows 18–62, Records 63–79, Life 80–99, the next tool crate from 100. Ids may have
/// gaps: `id` finds a field by name and fields travel as lists of ids, so nothing assumes
/// density. Each name and each id appears once.
pub const FIELDS: [(FieldId, &str); 87] = [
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
    // Threads and messages, Boards' round 3: a thread's privacy; a message's content parts, agent plan, tool call, transcript thread, the Records it links to, private delivery.
    (55, "privacy"),
    (56, "parts"),
    (57, "plan"),
    (58, "tool"),
    (59, "transcript"),
    (60, "mentions"),
    (61, "delivery"),
    (62, "delivery_error"),
    // Records (63–79): a Record's assignees (the adapter adds each person's Record id); an
    // extension schema's definition and a Record's values of it (rows of "extensions of record …").
    (63, "assignees"),
    (64, "schema"),
    (65, "schema_values"),
    // Life (80–99): the work fields, shared with the Record view; a Time Castle's Schedule rows; Karma rules.
    (80, "estimate_min"),
    (81, "spent_seconds"),
    (82, "running_since"),
    (83, "work_logs"),
    (84, "schedule_category"),
    (85, "from_ms"),
    (86, "until_ms"),
    (87, "schedule_preview"),
    (88, "queue_offset_ms"),
    (89, "queue_duration_ms"),
    (90, "intended_at_ms"),
    (91, "origin_rule"),
    (92, "schedule_status"),
    (93, "rule_state"),
    (94, "karma_condition"),
    (95, "karma_threshold"),
    (96, "karma_consequence"),
    // Life (97–139): a rule's shared fields; the JSON text of a live list's row (`LifeQuery::Rows`).
    (97, "karma_links"),
    (98, "life_data"),
    (300, "shader_uid"),
    // Insight (500–539): what a row of its queries is, and the JSON text of everything else it holds.
    (500, "insight_kind"),
    (501, "insight_data"),
];

pub const HEAD: FieldId = 1;
pub const BODY: FieldId = 2;
pub const QUANTITY: FieldId = 3;
pub const SLUG: FieldId = 5;
pub const CONCEPT: FieldId = 6;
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
    /// The fields each tool crate the Program installs reads beyond the Record fields (its own
    /// `FIELDS`, by name: Content never hard-codes an id, `05x`). Every name must have an id in
    /// [`super::FIELDS`]; a tool crate wired into the Program adds its line here (P-69).
    const TOOL_FIELDS: [(&str, &[&str]); 5] = [("lince-tools-spaces", &lince_tools_spaces::FIELDS), ("lince-tools-boards", &lince_tools_boards::FIELDS), ("lince-tools-life", &lince_tools_life::FIELDS), ("lince-tools-records", &lince_tools_records::FIELDS), ("lince-tools-insight", &lince_tools_insight::FIELDS)];

    #[test]
    fn ids_and_names_agree() {
        for (id, name) in super::FIELDS {
            assert_eq!(super::id(name), Some(id));
            assert_eq!(super::name(id), Some(name));
        }
        assert_eq!(super::id("uid"), None, "the uid is the Record id, not a field");
    }

    #[test]
    fn every_tool_field_has_an_id() {
        for (tool, names) in TOOL_FIELDS {
            for name in names {
                assert!(super::id(name).is_some(), "{tool}: {name}");
            }
        }
    }

    #[test]
    fn names_and_ids_are_unique_and_ids_ascend() {
        let mut names: Vec<&str> = super::FIELDS.iter().map(|(_, n)| *n).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), super::FIELDS.len(), "every name once");
        for pair in super::FIELDS.windows(2) {
            assert!(pair[0].0 < pair[1].0, "ids ascend, so none repeats: {:?} then {:?}", pair[0], pair[1]);
        }
        assert!(super::FIELDS.first().is_some_and(|(id, _)| *id >= 1), "0 is no field");
    }
}
