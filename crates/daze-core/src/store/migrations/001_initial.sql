-- Rows hold the full model value as JSON, plus only the columns a query needs to find or
-- order them. A new field in the model therefore needs no migration.

-- One row, bumped inside every transaction that changes something.
CREATE TABLE change_counter (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    value INTEGER NOT NULL
) STRICT;
INSERT INTO change_counter (id, value) VALUES (1, 0);

CREATE TABLE calendars (
    id TEXT PRIMARY KEY NOT NULL,
    -- Authoritative: reordering changes this column and leaves the JSON alone.
    sort_order INTEGER NOT NULL,
    json TEXT NOT NULL
) STRICT;

CREATE TABLE events (
    id TEXT PRIMARY KEY NOT NULL,
    calendar_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    uid TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('single', 'series', 'override')),
    -- Not a foreign key: a sync can deliver an override before its series, and a feed can
    -- contain one whose series is missing altogether.
    series_id TEXT,
    occurrence_key TEXT,
    -- Unix seconds, padded; see bounds.rs. An endless series has the largest integer as its
    -- upper bound rather than NULL so that one index range covers it.
    lower_bound INTEGER NOT NULL,
    upper_bound INTEGER NOT NULL,
    json TEXT NOT NULL,
    CHECK ((kind = 'override') = (series_id IS NOT NULL)),
    CHECK ((series_id IS NULL) = (occurrence_key IS NULL))
) STRICT;

-- Holds every column the range query filters on, so rows outside the window are rejected
-- without reading their JSON.
CREATE INDEX events_by_range ON events (upper_bound, lower_bound, calendar_id);
CREATE INDEX events_by_uid ON events (calendar_id, uid);
-- An override belongs to its series only within one calendar: a feed can name any ID it likes.
CREATE INDEX events_by_series ON events (series_id, calendar_id, occurrence_key)
    WHERE series_id IS NOT NULL;

-- Snoozed and other one-off alerts. `event_id` isn't a foreign key because iCloud events
-- live in EventKit and have no row here.
CREATE TABLE one_off_alerts (
    id TEXT PRIMARY KEY NOT NULL,
    event_id TEXT NOT NULL,
    occurrence_key TEXT NOT NULL,
    -- Unix microseconds.
    fire_at INTEGER NOT NULL
) STRICT;
CREATE INDEX one_off_alerts_by_time ON one_off_alerts (fire_at);
CREATE INDEX one_off_alerts_by_event ON one_off_alerts (event_id);

-- Triggers rather than code, so these also run for rows removed by a calendar's cascade.
-- They are separate because SQLite doesn't let a trigger fire itself: the overrides deleted
-- by the first must still fire the second.
CREATE TRIGGER events_delete_overrides AFTER DELETE ON events WHEN old.kind = 'series'
BEGIN
    DELETE FROM events WHERE series_id = old.id AND calendar_id = old.calendar_id;
END;
CREATE TRIGGER events_delete_one_off_alerts AFTER DELETE ON events
BEGIN
    DELETE FROM one_off_alerts WHERE event_id = old.id;
END;

CREATE TABLE alert_rules (
    id TEXT PRIMARY KEY NOT NULL,
    priority INTEGER NOT NULL,
    json TEXT NOT NULL
) STRICT;

CREATE TABLE alert_states (
    alert_id TEXT PRIMARY KEY NOT NULL,
    -- Unix microseconds.
    fired_at INTEGER,
    dismissed_at INTEGER,
    -- The later of the two, for pruning.
    updated_at INTEGER NOT NULL
) STRICT;
CREATE INDEX alert_states_by_time ON alert_states (updated_at);

CREATE TABLE settings (
    key TEXT PRIMARY KEY NOT NULL,
    json TEXT NOT NULL
) STRICT;

-- Kept apart from `settings` so a sync cursor can't outlive its calendar.
CREATE TABLE calendar_settings (
    calendar_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    json TEXT NOT NULL,
    PRIMARY KEY (calendar_id, key)
) STRICT;

CREATE TABLE outbox (
    -- AUTOINCREMENT never reuses a number, so ascending IDs are always the order of entry.
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    calendar_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    -- Which entries must be sent one after the other: all edits of one event share a key.
    event_key TEXT NOT NULL,
    payload TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    -- 'sending' survives a crash, and then means that nobody knows whether it arrived.
    state TEXT NOT NULL DEFAULT 'queued'
        CHECK (state IN ('queued', 'sending', 'conflict', 'failed')),
    -- Unix microseconds. Not to be sent before then.
    retry_at INTEGER
) STRICT;
CREATE INDEX outbox_by_calendar ON outbox (calendar_id, id);

-- Signed-in accounts. The row says only that there is one and what state it is in: who it
-- belongs to and its tokens are in the platform's secret store.
CREATE TABLE accounts (
    id TEXT PRIMARY KEY NOT NULL,
    json TEXT NOT NULL
) STRICT;

-- Alerts set in Daze on events that live somewhere else (iCloud, in EventKit) and so have no
-- row in `events` to hold them. Not tied to a calendar: an event can move to another one,
-- and copies of one event in two calendars share its alerts.
CREATE TABLE live_event_alerts (
    uid TEXT PRIMARY KEY NOT NULL,
    json TEXT NOT NULL
) STRICT;

-- The alerts Daze expected while they were still to come. One whose time is past is due only
-- if it is here, so an event that arrives after its alert time doesn't alert. `alert` is not
-- the ID the app sees but the same one without the key, which can change.
CREATE TABLE known_alerts (
    calendar_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    alert TEXT NOT NULL,
    -- Unix microseconds.
    fire_at INTEGER NOT NULL,
    PRIMARY KEY (calendar_id, alert, fire_at)
) STRICT, WITHOUT ROWID;

-- How far ahead a calendar's alerts were last computed, and in which time zone.
CREATE TABLE known_alert_spans (
    calendar_id TEXT PRIMARY KEY NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    -- Unix microseconds.
    until INTEGER NOT NULL,
    zone TEXT NOT NULL
) STRICT;

-- What the sync client keeps: everything it needs after a restart that isn't secret. What the
-- spaces are for is up to it. Empty unless the user has set up sync.
CREATE TABLE sync_state (
    space TEXT NOT NULL,
    key TEXT NOT NULL,
    value BLOB NOT NULL,
    PRIMARY KEY (space, key)
) STRICT;

-- Rows that changed and that sync hasn't looked at yet. They are noted by triggers, and so in
-- the same transaction as every change, whichever part of the engine made it.
CREATE TABLE sync_marks (
    kind TEXT NOT NULL CHECK (
        kind IN ('rule', 'alert_defaults', 'calendar', 'event', 'live_alerts', 'setting',
                 'mirroring_rule')),
    key TEXT NOT NULL,
    -- The row was created, so what other devices know about it may be newer than what it says.
    fresh INTEGER NOT NULL,
    PRIMARY KEY (kind, key)
) STRICT, WITHOUT ROWID;

-- Nothing is noted without this row, so a device that doesn't sync pays nothing.
CREATE VIEW sync_is_on AS SELECT 1 FROM sync_state WHERE space = 'app' AND key = 'on';

CREATE TRIGGER sync_rule_added AFTER INSERT ON alert_rules
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('rule', new.id, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;
CREATE TRIGGER sync_rule_changed AFTER UPDATE ON alert_rules
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('rule', new.id, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;
CREATE TRIGGER sync_rule_deleted AFTER DELETE ON alert_rules
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('rule', old.id, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;

CREATE TRIGGER sync_defaults_set AFTER INSERT ON settings
WHEN new.key = 'alert_defaults' AND EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('alert_defaults', '', 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;
CREATE TRIGGER sync_defaults_changed AFTER UPDATE ON settings
WHEN new.key = 'alert_defaults' AND EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('alert_defaults', '', 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;

CREATE TRIGGER sync_calendar_added AFTER INSERT ON calendars
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('calendar', new.id, 1)
    ON CONFLICT (kind, key) DO UPDATE SET fresh = 1;
END;
CREATE TRIGGER sync_calendar_changed AFTER UPDATE ON calendars
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('calendar', new.id, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;
CREATE TRIGGER sync_calendar_deleted AFTER DELETE ON calendars
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('calendar', old.id, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;

CREATE TRIGGER sync_event_added AFTER INSERT ON events
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('event', new.id, 1)
    ON CONFLICT (kind, key) DO UPDATE SET fresh = 1;
END;
CREATE TRIGGER sync_event_changed AFTER UPDATE ON events
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('event', new.id, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;
CREATE TRIGGER sync_event_deleted AFTER DELETE ON events
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('event', old.id, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;

CREATE TRIGGER sync_live_alerts_added AFTER INSERT ON live_event_alerts
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('live_alerts', new.uid, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;
CREATE TRIGGER sync_live_alerts_changed AFTER UPDATE ON live_event_alerts
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('live_alerts', new.uid, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;
CREATE TRIGGER sync_live_alerts_deleted AFTER DELETE ON live_event_alerts
WHEN EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('live_alerts', old.uid, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;

-- The app's settings that sync.
CREATE TRIGGER sync_setting_set AFTER INSERT ON settings
WHEN new.key IN ('default_calendar', 'default_event_minutes') AND EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('setting', new.key, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;
CREATE TRIGGER sync_setting_changed AFTER UPDATE ON settings
WHEN new.key IN ('default_calendar', 'default_event_minutes') AND EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('setting', new.key, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;
CREATE TRIGGER sync_setting_deleted AFTER DELETE ON settings
WHEN old.key IN ('default_calendar', 'default_event_minutes') AND EXISTS (SELECT 1 FROM sync_is_on)
BEGIN
    INSERT INTO sync_marks (kind, key, fresh) VALUES ('setting', old.key, 0)
    ON CONFLICT (kind, key) DO NOTHING;
END;

-- One-way mirroring rules. Synced across devices via sync_marks.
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

-- Device-local mirroring state (not synced).

-- Per-copy reconciliation memory keyed by the marker's rule and source hashes.
CREATE TABLE mirroring_copies (
    rule TEXT NOT NULL,
    source TEXT NOT NULL,
    json TEXT NOT NULL,
    PRIMARY KEY (rule, source)
) STRICT, WITHOUT ROWID;

-- Deleted Google event IDs that cannot be reused.
CREATE TABLE mirroring_spent (
    calendar_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    uid TEXT NOT NULL,
    PRIMARY KEY (calendar_id, uid)
) STRICT, WITHOUT ROWID;

-- Tombstones for rules deleted locally, used to clean up late copies from other devices.
CREATE TABLE mirroring_ended (
    -- Full rule ID, required to verify copy seals.
    rule TEXT PRIMARY KEY NOT NULL,
    calendar_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    -- Non-zero if the user kept copies as regular events.
    keeps INTEGER NOT NULL,
    -- Unix microseconds.
    ended_at INTEGER NOT NULL
) STRICT;

-- Source calendars chosen or confirmed on this device (required for iCloud calendars synced by name).
CREATE TABLE mirroring_confirmed (
    rule TEXT PRIMARY KEY NOT NULL,
    calendar_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE
) STRICT;

-- Events that were created again in another calendar. The original stays, hidden, until the new
-- one is known to be safe. Of this device only, like calendar_merges, so neither is synced.
CREATE TABLE event_moves (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    json TEXT NOT NULL
) STRICT;

-- Calendars whose events are on their way to another one, to be deleted once empty.
CREATE TABLE calendar_merges (
    source_id TEXT PRIMARY KEY NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    destination_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    json TEXT NOT NULL
) STRICT, WITHOUT ROWID;
