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
    kind TEXT NOT NULL CHECK (kind IN ('rule', 'alert_defaults', 'calendar', 'event', 'live_alerts')),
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
