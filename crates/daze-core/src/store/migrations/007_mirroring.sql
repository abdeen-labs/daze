-- Rules that copy events from one calendar to another. They sync, so they leave marks.
CREATE TEMP TABLE marks_before AS SELECT kind, key, fresh FROM sync_marks;
DROP TABLE sync_marks;
CREATE TABLE sync_marks (
    kind TEXT NOT NULL CHECK (
        kind IN ('rule', 'alert_defaults', 'calendar', 'event', 'live_alerts', 'setting',
                 'mirroring_rule')),
    key TEXT NOT NULL,
    -- The row was created, so what other devices know about it may be newer than what it says.
    fresh INTEGER NOT NULL,
    PRIMARY KEY (kind, key)
) STRICT, WITHOUT ROWID;
INSERT INTO sync_marks (kind, key, fresh) SELECT kind, key, fresh FROM temp.marks_before;
DROP TABLE temp.marks_before;

CREATE TABLE mirroring_rules (
    id TEXT PRIMARY KEY NOT NULL,
    json TEXT NOT NULL
) STRICT;

CREATE TRIGGER sync_mirroring_rule_added AFTER INSERT ON mirroring_rules
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('mirroring_rule', new.id, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;
CREATE TRIGGER sync_mirroring_rule_changed AFTER UPDATE ON mirroring_rules
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('mirroring_rule', new.id, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;
CREATE TRIGGER sync_mirroring_rule_deleted AFTER DELETE ON mirroring_rules
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('mirroring_rule', old.id, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;

-- Everything below stays on this device.

-- What the rules last wrote. `rule` and `source` are the two parts of a copy's mark.
CREATE TABLE mirroring_copies (
    rule TEXT NOT NULL,
    source TEXT NOT NULL,
    json TEXT NOT NULL,
    PRIMARY KEY (rule, source)
) STRICT, WITHOUT ROWID;

-- Event IDs that Google won't take again, because an event that had one was deleted.
CREATE TABLE mirroring_spent (
    calendar_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    uid TEXT NOT NULL,
    PRIMARY KEY (calendar_id, uid)
) STRICT, WITHOUT ROWID;

-- Rules deleted on this device, for copies that another device was still making.
CREATE TABLE mirroring_ended (
    -- The whole ID, which tells its copies from events that only claim to be.
    rule TEXT PRIMARY KEY NOT NULL,
    calendar_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    -- The user kept the copies as ordinary events.
    keeps INTEGER NOT NULL,
    -- Unix microseconds.
    ended_at INTEGER NOT NULL
) STRICT;

-- The source calendars that the user chose or confirmed on this device. For one in iCloud, which
-- other devices know by its name, nothing else says that it is the calendar the rule means.
CREATE TABLE mirroring_confirmed (
    rule TEXT PRIMARY KEY NOT NULL,
    calendar_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE
) STRICT;

-- An earlier version didn't read the mark that a copy carries on Google, so everything is read
-- again.
DELETE FROM calendar_settings WHERE key = 'google_sync_token';
