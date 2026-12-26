ALTER TABLE workspace_change ADD COLUMN effect_condition TEXT;
ALTER TABLE workspace_receipt ADD COLUMN effect_authority TEXT;

CREATE TABLE workspace_preview (
    request_id TEXT PRIMARY KEY,
    workspace_uid TEXT NOT NULL REFERENCES shared_workspace(uid) ON DELETE CASCADE,
    actor_uid TEXT NOT NULL,
    confirmation TEXT NOT NULL,
    expires_ms INTEGER NOT NULL
) STRICT;

CREATE INDEX workspace_preview_expiry ON workspace_preview(expires_ms);
CREATE INDEX workspace_preview_actor ON workspace_preview(actor_uid, expires_ms);
