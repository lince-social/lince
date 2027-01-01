CREATE TABLE organ_default_role (
    organ_uid TEXT PRIMARY KEY REFERENCES record(uid) ON DELETE CASCADE,
    role_id INTEGER REFERENCES role(id),
    revision INTEGER NOT NULL CHECK (revision > 0)
) STRICT;

CREATE VIEW actor_organ AS
SELECT p.uid AS person_uid, o.uid AS organ_uid,
       CASE WHEN (o.slug = 'local-organ' AND p.replica_root IS NULL AND l.organ_uid IS NULL)
                 OR (l.organ_uid = o.uid AND c.trust = 'known' AND c.pending_introduction = 0)
            THEN 1 ELSE 0 END AS trusted
FROM record p
LEFT JOIN organ_login l ON l.person_uid = p.uid
JOIN record o ON o.uid = coalesce(l.organ_uid, p.organ_uid, (SELECT uid FROM record WHERE slug = 'local-organ'))
LEFT JOIN organ_contact c ON c.record_uid = o.uid
WHERE (p.kind = 'person' OR EXISTS (SELECT 1 FROM record_extension f WHERE f.record_uid = p.uid AND f.namespace = 'lince.fiote'))
  AND p.deleted_at IS NULL AND o.kind = 'organ' AND o.deleted_at IS NULL;

CREATE VIEW inherited_role AS
SELECT a.person_uid, d.role_id
FROM actor_organ a JOIN organ_default_role d ON d.organ_uid = a.organ_uid
WHERE a.trusted = 1 AND d.role_id IS NOT NULL;

CREATE VIEW direct_role AS
SELECT person_uid, role_id FROM person_access WHERE role_id IS NOT NULL
UNION SELECT person_uid, role_id FROM person_role;

CREATE VIEW effective_role AS
SELECT person_uid, role_id FROM direct_role
UNION SELECT person_uid, role_id FROM inherited_role;
