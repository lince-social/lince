-- The definition triggers fill predicate_revision and unit_revision with a
-- second UPDATE right after an Assertion is inserted or its unit changes. That
-- UPDATE pins a definition version for the change already counted, so it does
-- not advance the subject's revision again.
DROP TRIGGER record_revision_assertion_update;
CREATE TRIGGER record_revision_assertion_update
AFTER UPDATE ON record_assertion
WHEN (NEW.predicate_revision IS OLD.predicate_revision AND NEW.unit_revision IS OLD.unit_revision)
    OR NEW.uid IS NOT OLD.uid
    OR NEW.subject_uid IS NOT OLD.subject_uid
    OR NEW.predicate_uid IS NOT OLD.predicate_uid
    OR NEW.object_uid IS NOT OLD.object_uid
    OR NEW.object_uri IS NOT OLD.object_uri
    OR NEW.role IS NOT OLD.role
    OR NEW.quantity_mantissa IS NOT OLD.quantity_mantissa
    OR NEW.quantity_scale IS NOT OLD.quantity_scale
    OR NEW.unit_uid IS NOT OLD.unit_uid
    OR NEW.asserted_by IS NOT OLD.asserted_by
    OR NEW.created_at IS NOT OLD.created_at
    OR NEW.retracted_at IS NOT OLD.retracted_at
    OR NEW.retracted_by IS NOT OLD.retracted_by
BEGIN
    SELECT RAISE(ABORT, 'Record revision is missing or exhausted')
    WHERE NOT EXISTS (
        SELECT 1 FROM record_revision
        WHERE record_uid = OLD.subject_uid AND revision > 0 AND revision < 9223372036854775807
    );
    SELECT RAISE(ABORT, 'Record revision is missing or exhausted')
    WHERE NOT EXISTS (
        SELECT 1 FROM record_revision
        WHERE record_uid = NEW.subject_uid AND revision > 0 AND revision < 9223372036854775807
    );
    UPDATE record_revision SET revision = revision + 1
    WHERE record_uid IN (OLD.subject_uid, NEW.subject_uid);
END;
