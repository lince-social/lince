-- Widen only the occurrence kind constraint. Keep original content hashes, parent
-- links, sequence positions, consumed cursors and immutable projections intact.
PRAGMA defer_foreign_keys = ON;
CREATE TEMP TABLE occurrence_0054 AS SELECT * FROM karma_occurrence;
DROP TRIGGER karma_occurrence_immutable_delete;
DELETE FROM karma_occurrence;
DROP TABLE karma_occurrence;
CREATE TABLE karma_occurrence (
    occurrence_hash TEXT PRIMARY KEY CHECK (length(occurrence_hash) = 71 AND occurrence_hash GLOB 'sha256:[0-9a-f]*'),
    cell_sequence INTEGER NOT NULL UNIQUE CHECK (cell_sequence >= 1),
    source_kind TEXT NOT NULL CHECK (source_kind IN (
        'schedule-tick', 'schedule-coalesced', 'calendar-tick', 'calendar-coalesced',
        'manual', 'fact', 'signal', 'decision', 'receipt', 'sync', 'sync-signal',
        'startup', 'owner', 'boundary', 'job')),
    source_identity TEXT NOT NULL CHECK (length(source_identity) = 71 AND source_identity GLOB 'sha256:[0-9a-f]*'),
    logical_at TEXT NOT NULL,
    parent_occurrence_hash TEXT REFERENCES karma_occurrence(occurrence_hash),
    envelope_json TEXT NOT NULL CHECK (json_valid(envelope_json)),
    received_at TEXT NOT NULL,
    UNIQUE (source_kind, source_identity)
) STRICT;
INSERT INTO karma_occurrence SELECT * FROM occurrence_0054 ORDER BY cell_sequence;
DROP TABLE occurrence_0054;
CREATE INDEX karma_occurrence_replay_order ON karma_occurrence(cell_sequence, occurrence_hash);
CREATE INDEX karma_occurrence_logical_order ON karma_occurrence(logical_at, source_kind, source_identity);
CREATE INDEX karma_occurrence_parent ON karma_occurrence(parent_occurrence_hash, cell_sequence);
CREATE TRIGGER karma_occurrence_immutable_update BEFORE UPDATE ON karma_occurrence
BEGIN SELECT RAISE(ABORT, 'Karma occurrences are immutable'); END;
CREATE TRIGGER karma_occurrence_immutable_delete BEFORE DELETE ON karma_occurrence
BEGIN SELECT RAISE(ABORT, 'Karma occurrences are immutable'); END;

-- Freeze only matching subscriptions, including their installation generation.
DROP TRIGGER karma_event_activation;
DROP TRIGGER karma_event_new_program;
DROP VIEW karma_active_event_interests;
CREATE VIEW karma_active_event_interests AS
    SELECT DISTINCT json_extract(n.value, '$.operation.source.kind') AS kind,
           coalesce(json_extract(n.value, '$.operation.source.record.target.uid'),
                    json_extract(n.value, '$.operation.source.signal.target.uid'),
                    json_extract(n.value, '$.operation.source.decision.target.uid'),
                    json_extract(n.value, '$.operation.source.receipt.target.uid'),
                    json_extract(n.value, '$.operation.source.channel'), '') AS subject,
           p.record_uid AS program_uid, p.handle_revision AS generation
    FROM karma_program p JOIN karma_program_revision r ON r.revision_hash = p.active_revision_hash,
         json_each(r.ast_json, '$.nodes') n
    WHERE p.status = 'active' AND json_extract(n.value, '$.operation.kind') = 'trigger'
      AND json_extract(n.value, '$.operation.source.kind') IN ('fact', 'signal', 'sync', 'decision', 'receipt',
          'startup', 'owner', 'boundary', 'job');
INSERT OR IGNORE INTO karma_event_interest SELECT * FROM karma_active_event_interests;
CREATE TRIGGER karma_event_activation AFTER UPDATE OF active_revision_hash, handle_revision ON karma_program
BEGIN
    DELETE FROM karma_event_interest WHERE program_uid = NEW.record_uid;
    INSERT INTO karma_event_interest SELECT * FROM karma_active_event_interests WHERE program_uid = NEW.record_uid;
END;
CREATE TRIGGER karma_event_new_program AFTER INSERT ON karma_program WHEN NEW.status = 'active'
BEGIN
    INSERT INTO karma_event_interest SELECT * FROM karma_active_event_interests WHERE program_uid = NEW.record_uid;
END;

-- The inbox is drained. Remember an emission even after the consumer retires,
-- so restart cannot redirect it to a different installation.
CREATE TABLE karma_host_publication (
    source TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    subject TEXT NOT NULL,
    at TEXT NOT NULL
) STRICT;
CREATE INDEX karma_operand_requests ON effect_queue(json_extract(payload,'$.geist.origin.context'))
    WHERE kind='geist';
CREATE INDEX karma_operand_recheck ON effect_queue(origin_uid, status,
    json_extract(payload,'$.geist.rule'), json_extract(payload,'$.geist.generation'),
    json_extract(payload,'$.geist.occurrence')) WHERE kind='geist';
