-- An audit needs the winning sequence for each field. Keep large operation payloads
-- out of the scan, and load just the winning rows afterwards.
CREATE INDEX sync_record_field_tip ON sync_op(uid, field, hlc DESC, seq DESC)
    WHERE tbl = 'record' AND kind = 'set';

-- Range scans find newly changed documents; point lookups stop at the
-- compaction threshold without counting the rest of a document's history.
CREATE INDEX sync_crdt_seq ON sync_op(seq, uid) WHERE tbl = 'record' AND kind = 'crdt';
CREATE INDEX sync_crdt_doc ON sync_op(uid, seq) WHERE tbl = 'record' AND kind = 'crdt';

CREATE INDEX sync_live_outbox ON sync_outbox(uid, contact_organ, seq) WHERE tbl='record' AND kind='crdt';
CREATE INDEX sync_outbox_delivery_order ON sync_outbox(contact_organ, seq);
CREATE INDEX sync_outbox_queued_seq ON sync_outbox(seq);

CREATE INDEX sync_prune_successor ON sync_op(tbl, uid, field, kind, replica_root, seq);

CREATE INDEX sync_record_doc_history ON sync_op(uid)
    WHERE tbl='record' AND kind IN ('crdt','snapshot');
CREATE INDEX sync_shared_vector ON sync_op(organ_uid, actor_cell, hlc)
    WHERE replica_root IS NULL;

CREATE INDEX sync_root_vector ON sync_op(replica_root, actor_cell, hlc)
    WHERE replica_root IS NOT NULL;

CREATE VIEW record_field_tip AS
SELECT op.* FROM (
             SELECT DISTINCT uid, field FROM sync_op INDEXED BY sync_record_field_tip
              WHERE tbl='record' AND kind='set'
         ) AS keys JOIN sync_op op ON op.seq = (
             SELECT seq FROM sync_op INDEXED BY sync_record_field_tip
              WHERE tbl='record' AND kind='set' AND uid=keys.uid AND field=keys.field
              ORDER BY hlc DESC, seq DESC LIMIT 1
         );

-- The empty scope tracks shared inputs such as record identities and relationships.
-- Ordinary edits to a Record's text or update timestamp affect only its file origin.
CREATE TABLE projection_file_sync_revision (
    scope TEXT PRIMARY KEY, revision INTEGER NOT NULL, generation BLOB
) WITHOUT ROWID;
-- An empty revision table makes Record changes free of sync bookkeeping writes
-- when nobody has configured a folder. Only changes to the configuration need
-- to consult the settings, including settings created before this migration.
-- A new generation distinguishes an off/on cycle even if a watcher was asleep.
CREATE VIEW configured_file_sync AS
    SELECT 1 AS enabled FROM directory_sync WHERE removed=0 AND json_extract(settings,'$.enabled')=1
    UNION ALL
    SELECT 1 FROM record_extension WHERE namespace='lince.file_sync'
        AND json_extract(fds,'$.enabled')=1 AND length(trim(json_extract(fds,'$.path')))>0;

INSERT INTO projection_file_sync_revision(scope, revision, generation) SELECT '', 0, randomblob(16) FROM configured_file_sync LIMIT 1;

CREATE TRIGGER file_sync_config_directory_insert AFTER INSERT ON directory_sync
BEGIN
    INSERT OR IGNORE INTO projection_file_sync_revision(scope, revision, generation) SELECT '', 0, randomblob(16) FROM configured_file_sync LIMIT 1;
END;
CREATE TRIGGER file_sync_config_directory_update AFTER UPDATE OF settings, removed ON directory_sync
BEGIN
    INSERT OR IGNORE INTO projection_file_sync_revision(scope, revision, generation) SELECT '', 0, randomblob(16) FROM configured_file_sync LIMIT 1;
    DELETE FROM projection_file_sync_revision WHERE NOT EXISTS (SELECT 1 FROM configured_file_sync);
END;
CREATE TRIGGER file_sync_config_directory_delete AFTER DELETE ON directory_sync
BEGIN
    DELETE FROM projection_file_sync_revision WHERE NOT EXISTS (SELECT 1 FROM configured_file_sync);
END;
CREATE TRIGGER file_sync_config_extension_insert AFTER INSERT ON record_extension WHEN NEW.namespace='lince.file_sync'
BEGIN
    INSERT OR IGNORE INTO projection_file_sync_revision(scope, revision, generation) SELECT '', 0, randomblob(16) FROM configured_file_sync LIMIT 1;
END;
CREATE TRIGGER file_sync_config_extension_update AFTER UPDATE OF namespace, fds ON record_extension WHEN OLD.namespace='lince.file_sync' OR NEW.namespace='lince.file_sync'
BEGIN
    INSERT OR IGNORE INTO projection_file_sync_revision(scope, revision, generation) SELECT '', 0, randomblob(16) FROM configured_file_sync LIMIT 1;
    DELETE FROM projection_file_sync_revision WHERE NOT EXISTS (SELECT 1 FROM configured_file_sync);
END;
CREATE TRIGGER file_sync_config_extension_delete AFTER DELETE ON record_extension WHEN OLD.namespace='lince.file_sync'
BEGIN
    DELETE FROM projection_file_sync_revision WHERE NOT EXISTS (SELECT 1 FROM configured_file_sync);
END;

CREATE TRIGGER file_sync_record_update AFTER UPDATE ON record
WHEN EXISTS (SELECT 1 FROM projection_file_sync_revision WHERE scope='')
BEGIN
    INSERT INTO projection_file_sync_revision(scope, revision)
    VALUES (CASE WHEN NEW.uid IS OLD.uid AND NEW.slug IS OLD.slug
                  AND NEW.kind IS OLD.kind AND NEW.organ_uid IS OLD.organ_uid
                  AND NEW.file_origin IS OLD.file_origin AND NEW.deleted_at IS OLD.deleted_at
                  AND NEW.quantity_mantissa IS OLD.quantity_mantissa AND NEW.quantity_scale IS OLD.quantity_scale
                  AND NEW.unit_uid IS OLD.unit_uid AND NEW.place_uid IS OLD.place_uid
                  AND NEW.head IS OLD.head
                 THEN coalesce(NEW.file_origin, 'personal') ELSE '' END, 1)
    ON CONFLICT(scope) DO UPDATE SET revision=revision+1;
END;
CREATE TRIGGER file_sync_record_insert AFTER INSERT ON record
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_delete AFTER DELETE ON record
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_assertion_insert AFTER INSERT ON record_assertion
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_assertion_update AFTER UPDATE ON record_assertion
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_assertion_delete AFTER DELETE ON record_assertion
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_extension_insert AFTER INSERT ON record_extension
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_extension_update AFTER UPDATE ON record_extension
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_extension_delete AFTER DELETE ON record_extension
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_insert AFTER INSERT ON concept
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_update AFTER UPDATE ON concept
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_delete AFTER DELETE ON concept
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_property_insert AFTER INSERT ON record_property
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_property_update AFTER UPDATE ON record_property
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_property_delete AFTER DELETE ON record_property
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_karma_frequency_insert AFTER INSERT ON karma_frequency
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_karma_frequency_update AFTER UPDATE ON karma_frequency
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_karma_frequency_delete AFTER DELETE ON karma_frequency
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_recurrence_insert AFTER INSERT ON recurrence
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_recurrence_update AFTER UPDATE ON recurrence
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_recurrence_delete AFTER DELETE ON recurrence
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_source_location_insert AFTER INSERT ON record_source_location
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_source_location_update AFTER UPDATE ON record_source_location
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_source_location_delete AFTER DELETE ON record_source_location
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_place_insert AFTER INSERT ON place
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_place_update AFTER UPDATE ON place
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_place_delete AFTER DELETE ON place
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_location_choice_insert AFTER INSERT ON record_location_choice
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_location_choice_update AFTER UPDATE ON record_location_choice
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_record_location_choice_delete AFTER DELETE ON record_location_choice
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_parent_insert AFTER INSERT ON concept_parent
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_parent_update AFTER UPDATE ON concept_parent
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_parent_delete AFTER DELETE ON concept_parent
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_equivalence_insert AFTER INSERT ON concept_equivalence
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_equivalence_update AFTER UPDATE ON concept_equivalence
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_equivalence_delete AFTER DELETE ON concept_equivalence
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_term_insert AFTER INSERT ON concept_term
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_term_update AFTER UPDATE ON concept_term
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_term_delete AFTER DELETE ON concept_term
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_source_insert AFTER INSERT ON concept_source
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_source_update AFTER UPDATE ON concept_source
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_concept_source_delete AFTER DELETE ON concept_source
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_terminology_hidden_insert AFTER INSERT ON terminology_hidden
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_terminology_hidden_update AFTER UPDATE ON terminology_hidden
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_terminology_hidden_delete AFTER DELETE ON terminology_hidden
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_terminology_context_insert AFTER INSERT ON terminology_context
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_terminology_context_update AFTER UPDATE ON terminology_context
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_terminology_context_delete AFTER DELETE ON terminology_context
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_terminology_choice_insert AFTER INSERT ON terminology_choice
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_terminology_choice_update AFTER UPDATE ON terminology_choice
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_terminology_choice_delete AFTER DELETE ON terminology_choice
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_vocabulary_role_insert AFTER INSERT ON vocabulary_role
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_vocabulary_role_update AFTER UPDATE ON vocabulary_role
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_vocabulary_role_delete AFTER DELETE ON vocabulary_role
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_vocabulary_role_concept_insert AFTER INSERT ON vocabulary_role_concept
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_vocabulary_role_concept_update AFTER UPDATE ON vocabulary_role_concept
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;
CREATE TRIGGER file_sync_vocabulary_role_concept_delete AFTER DELETE ON vocabulary_role_concept
BEGIN UPDATE projection_file_sync_revision SET revision=revision+1 WHERE scope=''; END;


-- Resolve source addresses from the URI index first. For ordinary unary
-- assertions there is no address to resolve. The object and subject are both
-- primary-key lookups even when an Organ owns thousands of Records.
DROP VIEW record_assertion_link;
CREATE VIEW record_assertion_link AS
SELECT a.*,
       CASE WHEN a.object_uid IS NOT NULL THEN a.object_uid
            WHEN a.object_uri IS NOT NULL THEN (
                SELECT CASE WHEN MIN(l.record_uid) = MAX(l.record_uid) THEN MIN(l.record_uid) END
                FROM record_source_location l INDEXED BY idx_record_source_location_uri
                CROSS JOIN record object ON object.uid = l.record_uid
                CROSS JOIN record subject ON subject.uid = a.subject_uid
                WHERE l.uri = a.object_uri AND object.deleted_at IS NULL
                  AND object.organ_uid IS subject.organ_uid
                  AND (object.replica_root IS NULL OR object.replica_root IS subject.replica_root)
            ) END AS target_uid
FROM record_assertion a;

-- A sibling's pending count needs only these index entries, never its payloads.
CREATE INDEX sync_general_feed_seq ON sync_op(organ_uid, seq) WHERE replica_root IS NULL;

-- Keep the existing deletion-state prefix and let batched live-Record lookups
-- seek individual IDs instead of visiting every live Record.
DROP INDEX idx_record_deleted;
CREATE INDEX idx_record_deleted ON record(deleted_at, uid);
