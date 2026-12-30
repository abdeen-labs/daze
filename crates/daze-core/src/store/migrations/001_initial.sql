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
    payload TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
) STRICT;
CREATE INDEX outbox_by_calendar ON outbox (calendar_id, id);
