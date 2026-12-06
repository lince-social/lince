CREATE TABLE inventory_unit (
    resource TEXT PRIMARY KEY, unit TEXT NOT NULL, scale INTEGER NOT NULL
);
CREATE TABLE inventory_event (
    revision INTEGER PRIMARY KEY, owner TEXT NOT NULL, request TEXT NOT NULL,
    payload TEXT NOT NULL, effective_at INTEGER NOT NULL, learned_at INTEGER NOT NULL, UNIQUE(owner,request)
);
CREATE INDEX inventory_learned ON inventory_event(learned_at, revision);
CREATE TABLE inventory_account (
    id INTEGER PRIMARY KEY, resource TEXT NOT NULL REFERENCES inventory_unit(resource),
    lot TEXT NOT NULL, location TEXT NOT NULL, owner TEXT NOT NULL, custodian TEXT NOT NULL, bucket TEXT NOT NULL,
    -- STRICT ANY preserves INTEGER on the common path and TEXT for signed-128 overflow.
    balance ANY NOT NULL DEFAULT 0, entries INTEGER NOT NULL DEFAULT 0,
    max_effective INTEGER NOT NULL DEFAULT -9223372036854775808,
    UNIQUE(resource,lot,location,owner,custodian,bucket)
) STRICT;
CREATE TABLE inventory_posting (
    seq INTEGER PRIMARY KEY, revision INTEGER NOT NULL REFERENCES inventory_event(revision),
    account INTEGER NOT NULL REFERENCES inventory_account(id), delta ANY NOT NULL
) STRICT;
CREATE INDEX inventory_posting_history ON inventory_posting(account,revision,seq);
CREATE TABLE inventory_checkpoint (
    account INTEGER NOT NULL, seq INTEGER NOT NULL, revision INTEGER NOT NULL,
    max_effective INTEGER NOT NULL, balance ANY NOT NULL, PRIMARY KEY(account,seq)
) STRICT;
CREATE TABLE inventory_origin (
    owner TEXT NOT NULL, resource TEXT NOT NULL, lot TEXT NOT NULL, parent TEXT,
    first_revision INTEGER NOT NULL REFERENCES inventory_event(revision),
    price TEXT, PRIMARY KEY(owner,resource,lot)
);
-- Cell-local durable allotment and reconnect queue. Importing the same grant twice never refills it.
CREATE TABLE inventory_wallet (
    owner TEXT NOT NULL, grant_id TEXT NOT NULL, payload TEXT NOT NULL, remaining TEXT NOT NULL, PRIMARY KEY(owner,grant_id)
);
CREATE TABLE inventory_outbox (
    owner TEXT NOT NULL, request TEXT NOT NULL, grant_id TEXT NOT NULL,
    payload TEXT NOT NULL, acknowledged INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(owner,request),
    FOREIGN KEY(owner,grant_id) REFERENCES inventory_wallet(owner,grant_id)
);
CREATE INDEX inventory_pending ON inventory_outbox(owner,acknowledged);
