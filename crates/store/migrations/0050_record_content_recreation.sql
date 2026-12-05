-- Saved Record content outlives a deleted Record row, so a Record created again
-- with the same uid continues its content versions instead of reusing revision 1.
DROP TRIGGER record_content_insert;
CREATE TRIGGER record_content_insert AFTER INSERT ON record BEGIN
    INSERT INTO record_content_version SELECT NEW.uid,COALESCE(MAX(revision),0)+1,json_object('slug',NEW.slug,'kind',NEW.kind,'head',NEW.head,'body',NEW.body,'quantity_mantissa',NEW.quantity_mantissa,'quantity_scale',NEW.quantity_scale,'unit_uid',NEW.unit_uid,'place_uid',NEW.place_uid,'deleted_at',NEW.deleted_at),NEW.updated_at FROM record_content_version WHERE record_uid=NEW.uid;
END;
