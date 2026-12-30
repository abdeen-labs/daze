-- Signed-in accounts. The row says only that there is one and what state it is in: who it
-- belongs to and its tokens are in the platform's secret store.
CREATE TABLE accounts (
    id TEXT PRIMARY KEY NOT NULL,
    json TEXT NOT NULL
) STRICT;

-- Which entries must be sent one after the other: all edits of one event share a key.
ALTER TABLE outbox ADD COLUMN event_key TEXT NOT NULL DEFAULT '';
-- 'sending' survives a crash, and then means that nobody knows whether it arrived.
ALTER TABLE outbox ADD COLUMN state TEXT NOT NULL DEFAULT 'queued'
    CHECK (state IN ('queued', 'sending', 'conflict', 'failed'));
-- Unix microseconds. Not to be sent before then.
ALTER TABLE outbox ADD COLUMN retry_at INTEGER;
