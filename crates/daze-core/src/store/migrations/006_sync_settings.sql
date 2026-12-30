-- The app's settings sync too. A CHECK can't be changed, so the table of marks is made again. The
-- triggers refer to it by name and stay.
CREATE TEMP TABLE marks_before AS SELECT kind, key, fresh FROM sync_marks;
DROP TABLE sync_marks;
CREATE TABLE sync_marks (
    kind TEXT NOT NULL CHECK (
        kind IN ('rule', 'alert_defaults', 'calendar', 'event', 'live_alerts', 'setting')),
    key TEXT NOT NULL,
    -- The row was created, so what other devices know about it may be newer than what it says.
    fresh INTEGER NOT NULL,
    PRIMARY KEY (kind, key)
) STRICT, WITHOUT ROWID;
INSERT INTO sync_marks (kind, key, fresh) SELECT kind, key, fresh FROM temp.marks_before;
DROP TABLE temp.marks_before;

-- What a device that syncs already had set before this.
INSERT INTO sync_marks (kind, key, fresh)
SELECT 'setting', key, 0 FROM settings
WHERE key IN ('default_calendar', 'default_event_minutes') AND EXISTS (SELECT 1 FROM sync_is_on);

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
