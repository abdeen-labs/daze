-- Rows store the full model as JSON alongside only the columns needed for filtering or ordering,
-- so adding model fields does not require a schema migration.

-- Single-row counter incremented inside every mutating transaction.
CREATE TABLE change_counter (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    value INTEGER NOT NULL
) STRICT;
INSERT INTO change_counter (id, value) VALUES (1, 0);

CREATE TABLE calendars (
    id TEXT PRIMARY KEY NOT NULL,
    -- Authoritative sort position; reordering updates this column without modifying the JSON.
    sort_order INTEGER NOT NULL,
    json TEXT NOT NULL
) STRICT;

CREATE TABLE events (
    id TEXT PRIMARY KEY NOT NULL,
    calendar_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    uid TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('single', 'series', 'override')),
    -- Not a foreign key: sync can deliver an override before its parent series, and subscribed
    -- feeds can contain orphaned overrides.
    series_id TEXT,
    occurrence_key TEXT,
    -- Padded Unix seconds; see bounds.rs. Unbounded series use i64::MAX rather than NULL so a
    -- single index range query covers them.
    lower_bound INTEGER NOT NULL,
    upper_bound INTEGER NOT NULL,
    json TEXT NOT NULL,
    CHECK ((kind = 'override') = (series_id IS NOT NULL)),
    CHECK ((series_id IS NULL) = (occurrence_key IS NULL))
) STRICT;

-- Covers all range-query filter columns so out-of-window rows are skipped without reading JSON.
CREATE INDEX events_by_range ON events (upper_bound, lower_bound, calendar_id);
CREATE INDEX events_by_uid ON events (calendar_id, uid);
-- Scoped by calendar_id because subscribed feeds can supply arbitrary series IDs.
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

-- Enforced via triggers so cascades from calendar deletion also clean up dependent rows.
-- Split into two triggers because SQLite does not recurse into the same trigger when deleting
-- overrides.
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

-- Separate from `settings` so per-calendar state (such as sync cursors) cascades on deletion.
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
    -- Per-event ordering key; all queued mutations for one event execute sequentially.
    event_key TEXT NOT NULL,
    payload TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    -- 'sending' persists across crashes to indicate an uncertain delivery state.
    state TEXT NOT NULL DEFAULT 'queued'
        CHECK (state IN ('queued', 'sending', 'conflict', 'failed')),
    -- Unix microseconds; earliest eligible retry time.
    retry_at INTEGER
) STRICT;
CREATE INDEX outbox_by_calendar ON outbox (calendar_id, id);

-- Signed-in provider accounts (status only; identity and tokens are stored in the platform
-- keychain).
CREATE TABLE accounts (
    id TEXT PRIMARY KEY NOT NULL,
    json TEXT NOT NULL
) STRICT;

-- Custom alerts for external events (iCloud/EventKit) that have no row in `events`. Keyed by
-- UID rather than calendar so alerts follow moved events and shared UIDs.
CREATE TABLE live_event_alerts (
    uid TEXT PRIMARY KEY NOT NULL,
    json TEXT NOT NULL
) STRICT;

-- Alerts scheduled while still in the future. Past alerts fire only if recorded here, avoiding
-- spurious alerts for newly synced historical events. `alert` omits the mutable occurrence key.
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

-- Non-secret sync client persistence, namespaced by `space`. Empty when sync is disabled.
CREATE TABLE sync_state (
    space TEXT NOT NULL,
    key TEXT NOT NULL,
    value BLOB NOT NULL,
    PRIMARY KEY (space, key)
) STRICT;

-- Pending local mutations for sync, populated by triggers within the originating transaction.
CREATE TABLE sync_marks (
    kind TEXT NOT NULL CHECK (
        kind IN ('rule', 'alert_defaults', 'calendar', 'event', 'live_alerts', 'setting',
                 'mirroring_rule')),
    key TEXT NOT NULL,
    -- Set to 1 on row insertion so remote state can win over newly created local rows.
    fresh INTEGER NOT NULL,
    PRIMARY KEY (kind, key)
) STRICT, WITHOUT ROWID;

-- Guard view so sync triggers are no-ops when sync is disabled.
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

-- Synced app settings.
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

-- Pending cross-calendar event moves. The original event stays hidden until the recreated copy
-- is durably saved. Device-local (like calendar_merges) and not synced.
CREATE TABLE event_moves (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    json TEXT NOT NULL
) STRICT;

-- Active calendar merges whose events are being moved before deleting the source calendar.
CREATE TABLE calendar_merges (
    source_id TEXT PRIMARY KEY NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    destination_id TEXT NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    json TEXT NOT NULL
) STRICT, WITHOUT ROWID;
