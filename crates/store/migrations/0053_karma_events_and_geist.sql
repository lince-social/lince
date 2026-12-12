-- Widen only the occurrence kind constraint. Keep original content hashes, parent
-- links, sequence positions, consumed cursors and immutable projections intact.
PRAGMA defer_foreign_keys = ON;
CREATE TEMP TABLE occurrence_0053 AS SELECT * FROM karma_occurrence;
DROP TRIGGER karma_occurrence_immutable_delete;
DELETE FROM karma_occurrence;
DROP TABLE karma_occurrence;
CREATE TABLE karma_occurrence (
    occurrence_hash TEXT PRIMARY KEY CHECK (length(occurrence_hash) = 71 AND occurrence_hash GLOB 'sha256:[0-9a-f]*'),
    cell_sequence INTEGER NOT NULL UNIQUE CHECK (cell_sequence >= 1),
    source_kind TEXT NOT NULL CHECK (source_kind IN (
        'schedule-tick', 'schedule-coalesced', 'calendar-tick', 'calendar-coalesced',
        'manual', 'fact', 'signal', 'decision', 'receipt', 'sync', 'sync-signal')),
    source_identity TEXT NOT NULL CHECK (length(source_identity) = 71 AND source_identity GLOB 'sha256:[0-9a-f]*'),
    logical_at TEXT NOT NULL,
    parent_occurrence_hash TEXT REFERENCES karma_occurrence(occurrence_hash),
    envelope_json TEXT NOT NULL CHECK (json_valid(envelope_json)),
    received_at TEXT NOT NULL,
    UNIQUE (source_kind, source_identity)
) STRICT;
INSERT INTO karma_occurrence SELECT * FROM occurrence_0053 ORDER BY cell_sequence;
DROP TABLE occurrence_0053;
CREATE INDEX karma_occurrence_replay_order ON karma_occurrence(cell_sequence, occurrence_hash);
CREATE INDEX karma_occurrence_logical_order ON karma_occurrence(logical_at, source_kind, source_identity);
CREATE INDEX karma_occurrence_parent ON karma_occurrence(parent_occurrence_hash, cell_sequence);
CREATE TRIGGER karma_occurrence_immutable_update BEFORE UPDATE ON karma_occurrence
BEGIN SELECT RAISE(ABORT, 'Karma occurrences are immutable'); END;
CREATE TRIGGER karma_occurrence_immutable_delete BEFORE DELETE ON karma_occurrence
BEGIN SELECT RAISE(ABORT, 'Karma occurrences are immutable'); END;

-- Index trigger interests when definitions change. The normal Fact path never
-- parses a Program. An empty subject denotes a wildcard Fact or Sync.
CREATE TABLE karma_event_interest (
    kind TEXT NOT NULL,
    subject TEXT NOT NULL,
    program_uid TEXT NOT NULL,
    generation INTEGER NOT NULL,
    PRIMARY KEY(kind, subject, program_uid)
) STRICT;
CREATE INDEX karma_event_interest_program ON karma_event_interest(program_uid);
CREATE VIEW karma_active_event_interests AS
    SELECT DISTINCT json_extract(n.value, '$.operation.source.kind') AS kind,
           coalesce(json_extract(n.value, '$.operation.source.record.target.uid'),
                    json_extract(n.value, '$.operation.source.signal.target.uid'),
                    json_extract(n.value, '$.operation.source.decision.target.uid'),
                    json_extract(n.value, '$.operation.source.receipt.target.uid'), '') AS subject,
           p.record_uid AS program_uid, p.handle_revision AS generation
    FROM karma_program p JOIN karma_program_revision r ON r.revision_hash = p.active_revision_hash,
         json_each(r.ast_json, '$.nodes') n
    WHERE p.status = 'active' AND json_extract(n.value, '$.operation.kind') = 'trigger'
      AND json_extract(n.value, '$.operation.source.kind') IN ('fact', 'signal', 'sync', 'decision', 'receipt');
INSERT INTO karma_event_interest SELECT * FROM karma_active_event_interests;
CREATE TRIGGER karma_event_activation AFTER UPDATE OF active_revision_hash, handle_revision ON karma_program
BEGIN
    DELETE FROM karma_event_interest WHERE program_uid = NEW.record_uid;
    INSERT INTO karma_event_interest SELECT * FROM karma_active_event_interests WHERE program_uid = NEW.record_uid;
END;
CREATE TRIGGER karma_event_new_program AFTER INSERT ON karma_program WHEN NEW.status = 'active'
BEGIN
    INSERT INTO karma_event_interest SELECT * FROM karma_active_event_interests WHERE program_uid = NEW.record_uid;
END;

-- An event and its eligible activation generations enter the inbox in the
-- transaction that produced them. Expansion is bounded and replayable.
CREATE TABLE karma_event_inbox (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    subject TEXT NOT NULL,
    source TEXT NOT NULL,
    at TEXT NOT NULL,
    concepts TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(concepts)),
    members TEXT NOT NULL CHECK(json_valid(members)),
    ancestry TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(ancestry)),
    UNIQUE(kind, subject, source)
) STRICT;
CREATE TABLE karma_event_scope (
    occurrence_hash TEXT PRIMARY KEY REFERENCES karma_occurrence(occurrence_hash),
    inbox_seq INTEGER,
    members TEXT NOT NULL CHECK(json_valid(members)),
    ancestry TEXT NOT NULL CHECK(json_valid(ancestry))
) STRICT;
CREATE TRIGGER karma_observe_fact AFTER INSERT ON fact
WHEN EXISTS (SELECT 1 FROM karma_event_interest
             WHERE kind IN ('fact', NEW.cause_kind, CASE WHEN NEW.cause_kind = 'sync' THEN 'signal' END)
               AND subject IN ('', NEW.record_uid))
BEGIN
    INSERT INTO karma_event_inbox(kind,subject,source,at,concepts,members)
    SELECT CASE WHEN NEW.cause_kind IN ('signal', 'sync') THEN NEW.cause_kind ELSE 'fact' END,
           NEW.record_uid, NEW.uid, NEW.at,
           (WITH RECURSIVE membership(uid) AS (
               SELECT predicate_uid FROM record_assertion WHERE subject_uid = NEW.record_uid AND retracted_at IS NULL
               UNION SELECT p.parent_uid FROM concept_parent p JOIN membership m ON m.uid = p.concept_uid
           ) SELECT json_group_array(uid) FROM membership),
           json_group_object(program_uid,generation)
    FROM (SELECT DISTINCT program_uid, generation FROM karma_event_interest
          WHERE kind IN ('fact', NEW.cause_kind, CASE WHEN NEW.cause_kind = 'sync' THEN 'signal' END)
            AND subject IN ('', NEW.record_uid));
END;
CREATE TRIGGER karma_observe_decision AFTER UPDATE OF answer,decided_at ON decision
WHEN NEW.decided_at IS NOT NULL AND (OLD.decided_at IS NOT NEW.decided_at OR OLD.answer IS NOT NEW.answer)
BEGIN
    INSERT OR IGNORE INTO karma_event_inbox(kind,subject,source,at,members)
    SELECT 'decision', NEW.record_uid, NEW.record_uid || ':' || NEW.decided_at,
           NEW.decided_at, json_group_object(program_uid,generation)
    FROM karma_event_interest WHERE kind = 'decision' AND subject = NEW.record_uid
    HAVING count(*) > 0;
END;
CREATE TRIGGER karma_observe_receipt AFTER UPDATE OF status ON effect_queue
WHEN NEW.status IN ('done', 'failed') AND OLD.status IS NOT NEW.status AND NEW.origin_uid IS NOT NULL
  AND NEW.finished_at IS NOT NULL
BEGIN
    INSERT OR IGNORE INTO karma_event_inbox(kind,subject,source,at,members,ancestry)
    SELECT 'receipt', NEW.origin_uid, NEW.uid || ':' || NEW.attempts, NEW.finished_at,
           json_group_object(program_uid,generation),
           CASE WHEN json_valid(NEW.payload) THEN coalesce(json_extract(NEW.payload,'$.geist.ancestry'),
                json_extract(NEW.payload,'$.karma_ancestry'),'[]') ELSE '[]' END
    FROM karma_event_interest WHERE kind = 'receipt' AND subject = NEW.origin_uid
    HAVING count(*) > 0;
END;

-- Local activation. Never copied by Program import or inferred from a template.
CREATE TABLE karma_geist_route (
    program_uid TEXT NOT NULL REFERENCES karma_program(record_uid),
    revision TEXT NOT NULL REFERENCES karma_program_revision(revision_hash),
    generation INTEGER NOT NULL,
    template TEXT NOT NULL,
    target TEXT NOT NULL REFERENCES record(uid),
    actor TEXT,
    binding TEXT NOT NULL CHECK(json_valid(binding)),
    route_id TEXT NOT NULL UNIQUE,
    first_sequence INTEGER NOT NULL,
    after_inbox INTEGER NOT NULL,
    PRIMARY KEY(program_uid, template)
) STRICT;
CREATE TABLE karma_geist_delivery (
    invocation_id TEXT PRIMARY KEY,
    input_digest TEXT NOT NULL,
    effect_uid TEXT NOT NULL UNIQUE REFERENCES effect_queue(uid),
    reply TEXT CHECK(reply IS NULL OR json_valid(reply)),
    sample_uid TEXT,
    observed_at TEXT,
    completed_at TEXT
) STRICT;
CREATE INDEX karma_geist_pending ON karma_geist_delivery(effect_uid) WHERE reply IS NULL;
CREATE UNIQUE INDEX karma_geist_sample ON karma_geist_delivery(sample_uid) WHERE sample_uid IS NOT NULL;
