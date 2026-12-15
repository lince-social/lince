"""Migrate a populated pre-Geist database, including an existing consumer cursor."""
import hashlib
import json
from pathlib import Path
import sqlite3


def digest(n):
    return "sha256:" + f"{n:064x}"


def require(ok, message):
    if not ok:
        raise AssertionError(message)


def upgrade():
    root = Path(__file__).resolve().parents[1]
    db = sqlite3.connect(":memory:", isolation_level=None)
    db.execute("PRAGMA foreign_keys=ON")
    applied = 0
    migration = None
    for line in (root / "migrations.sha384").read_text().splitlines():
        checksum, name = line.split()
        path = root / "migrations" / name
        source = path.read_bytes()
        require(hashlib.sha384(source).hexdigest() == checksum, f"Checksum mismatch in {name}")
        if name.startswith("0053_"):
            migration = source.decode()
            break
        try:
            db.executescript("BEGIN;\n" + source.decode() + "\nCOMMIT;")
        except sqlite3.Error as error:
            raise RuntimeError(name) from error
        applied += 1
    require(migration and applied, "Missing prior schema or migration 0053")
    now = "2026-12-01T10:00:00Z"
    def event(n, kind, parent=None):
        db.execute("INSERT INTO karma_occurrence VALUES (?,?,?,?,?,?,?,?)",
                   (digest(n), n, kind, digest(100+n), now, parent, "{}", now))
    event(1, "schedule-tick")
    event(2, "calendar-coalesced", digest(1))
    db.execute("INSERT INTO karma_occurrence_program_epoch VALUES (?,?,?,?,?,?,?,?,?,?)",
               (digest(2), 2, digest(401), "{}", 3, 1, 0, now, now, None))
    def snapshot():
        return (db.execute("SELECT * FROM karma_occurrence ORDER BY cell_sequence").fetchall(),
                db.execute("SELECT * FROM karma_occurrence_program_epoch").fetchall())
    before = snapshot()
    db.executescript("BEGIN;\n" + migration + "\nCOMMIT;")
    require(snapshot() == before, "The migration changed event lineage or consumer position")
    for n, kind in enumerate(("manual", "fact", "signal", "decision", "receipt",
                              "sync", "sync-signal"), start=3):
        event(n, kind, digest(2))
    db.execute("INSERT INTO karma_event_scope VALUES (?,NULL,'{}','[]')", (digest(9),))
    before = snapshot()
    source = (root / "migrations" / "0054_karma_host_events.sql").read_bytes()
    require(hashlib.sha384(source).hexdigest() + "  0054_karma_host_events.sql"
            in (root / "migrations.sha384").read_text().splitlines(), "Missing host event migration digest")
    db.executescript("BEGIN;\n" + source.decode() + "\nCOMMIT;")
    require(snapshot() == before, "Host event migration changed the occurrence history")
    require(db.execute("SELECT occurrence_hash FROM karma_event_scope").fetchone() == (digest(9),),
            "Existing subscription scope was lost")
    for n, kind in enumerate(("startup", "owner", "boundary", "job"), start=10):
        event(n, kind, digest(9))
    for sql in ("DELETE FROM karma_occurrence WHERE cell_sequence=9",
                "UPDATE karma_occurrence SET envelope_json='[]' WHERE cell_sequence=3"):
        try:
            db.execute(sql)
        except sqlite3.IntegrityError:
            continue
        raise AssertionError(f"Occurrence was mutable under {sql}")
    db.execute("INSERT INTO record(uid, organ_uid, created_at, updated_at) VALUES ('stock', 'lab', ?, ?)", (now, now))

    def fact(uid, cause):
        db.execute("""INSERT INTO fact(uid, record_uid, delta_mantissa, delta_scale, at,
                        cause_kind, prev_hash, hash) VALUES (?, 'stock', '125', 2, ?, ?, '', ?)""",
                   (uid, now, cause, digest(501)))

    fact("before", "manual")
    require(not db.execute("SELECT seq FROM karma_event_inbox").fetchone(), "Unobserved work queued")
    db.executemany("INSERT INTO karma_event_interest VALUES (?, ?, ?, ?)",
                   [("fact", "stock", "a", 2), ("fact", "", "a", 2), ("signal", "stock", "b", 3),
                    ("fact", "other", "c", 1)])
    db.execute("BEGIN")
    fact("rolled-back", "signal")
    db.execute("ROLLBACK")
    fact("local", "manual")
    fact("sensor", "signal")
    db.execute("UPDATE karma_event_interest SET generation=4 WHERE program_uid='a'")
    fact("remote", "sync")
    queued = [(kind, source, json.loads(members)) for kind, source, members in
              db.execute("SELECT kind, source, members FROM karma_event_inbox ORDER BY seq")]
    require(queued == [("fact", "local", {"a": 2}), ("signal", "sensor", {"a": 2, "b": 3}),
                       ("sync", "remote", {"a": 4, "b": 3})], queued)
    require(not db.execute("PRAGMA foreign_key_check").fetchall(), "Broken foreign key")
    require(db.execute("PRAGMA integrity_check").fetchall() == [("ok",)], "Integrity check failed")
    db.close()
    print(f"Passed {applied} prior migrations and Geist 0053–0054, including lineage, immutability and transactional wakeups")


if __name__ == "__main__":
    upgrade()
