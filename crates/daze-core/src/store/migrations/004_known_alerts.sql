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

-- How far ahead a calendar's alerts were last worked out, and in which zone.
CREATE TABLE known_alert_spans (
    calendar_id TEXT PRIMARY KEY NOT NULL REFERENCES calendars (id) ON DELETE CASCADE,
    -- Unix microseconds.
    until INTEGER NOT NULL,
    zone TEXT NOT NULL
) STRICT;
-- Everything in the calendars there are already is known.
INSERT INTO known_alert_spans (calendar_id, until, zone) SELECT id, 0, '' FROM calendars;
