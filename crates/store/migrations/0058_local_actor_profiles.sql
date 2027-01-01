CREATE TABLE local_actor_profile (
    person_uid TEXT PRIMARY KEY REFERENCES record(uid) ON DELETE CASCADE,
    description TEXT NOT NULL DEFAULT '' CHECK (length(description) <= 4096),
    picture BLOB CHECK (length(picture) <= 2097152),
    revision INTEGER NOT NULL CHECK (revision > 0)
) STRICT;
