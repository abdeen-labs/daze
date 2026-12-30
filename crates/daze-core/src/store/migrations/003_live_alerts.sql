-- Alerts set in Daze on events that live somewhere else (iCloud, in EventKit) and so have no
-- row in `events` to hold them. Not tied to a calendar: an event can move to another one,
-- and copies of one event in two calendars share its alerts.
CREATE TABLE live_event_alerts (
    uid TEXT PRIMARY KEY NOT NULL,
    json TEXT NOT NULL
) STRICT;
