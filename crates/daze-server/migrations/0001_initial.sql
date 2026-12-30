-- Every table belongs to an account and goes with it, except two that hold nothing about one:
-- invites that nobody has used, and the hashed nonces of recent requests.
--
-- Times are Unix seconds by the server's clock and not by Postgres's, so that tests can move it.
-- Everything named `sealed`, `wrapped` or `proof` is ciphertext that only devices can read.

CREATE TABLE accounts (
    account_id bytea PRIMARY KEY CHECK (octet_length(account_id) = 16),
    generation bigint NOT NULL,
    rotation_needed boolean NOT NULL DEFAULT false,
    -- The number of the latest change. Whoever changes anything holds a lock on this row, which
    -- is what makes the numbers of committed changes free of gaps that fill up later.
    change_seq bigint NOT NULL,
    roster_id bytea NOT NULL,
    recovery_login_key bytea NOT NULL UNIQUE,
    recovery_wrapped_key bytea NOT NULL,
    created_at bigint NOT NULL
);

CREATE TABLE invites (
    code_hash bytea PRIMARY KEY,
    created_at bigint NOT NULL,
    -- Set once used. Deleting the account deletes the invite, so the code can't be used again.
    account_id bytea REFERENCES accounts ON DELETE CASCADE
);
CREATE INDEX invites_account ON invites (account_id);

CREATE TABLE devices (
    account_id bytea NOT NULL REFERENCES accounts ON DELETE CASCADE,
    device_id bytea NOT NULL UNIQUE,
    signing_key bytea NOT NULL,
    sealing_key bytea NOT NULL,
    platform text NOT NULL CHECK (platform IN ('macos', 'ios')),
    added_at bigint NOT NULL,
    push_token text,
    push_environment text CHECK (push_environment IN ('development', 'production')),
    push_registered_at bigint,
    -- When it was last sent a sync push, to space them out.
    last_sync_push_at bigint,
    PRIMARY KEY (account_id, device_id),
    UNIQUE (push_token, push_environment),
    CHECK ((push_token IS NULL) = (push_environment IS NULL))
);

-- Kept so that a removed device can be told so, and can't come back under the same ID.
CREATE TABLE removed_devices (
    account_id bytea NOT NULL REFERENCES accounts ON DELETE CASCADE,
    device_id bytea NOT NULL UNIQUE,
    signing_key bytea NOT NULL,
    sealing_key bytea NOT NULL,
    removed_at bigint NOT NULL,
    -- The recovery key in force at the time. A client that finds an unlisted device among those
    -- removed under the present key knows that the key has to be replaced.
    recovery_login_key bytea NOT NULL,
    PRIMARY KEY (account_id, device_id)
);

-- The account key as the last rotation encrypted it to each device.
CREATE TABLE device_keys (
    account_id bytea NOT NULL,
    device_id bytea NOT NULL,
    sealed_key bytea NOT NULL,
    PRIMARY KEY (account_id, device_id),
    FOREIGN KEY (account_id, device_id) REFERENCES devices ON DELETE CASCADE
);

CREATE TABLE pairing_sessions (
    session_id bytea PRIMARY KEY,
    -- Unknown until the approval when a new Mac opened it.
    account_id bytea REFERENCES accounts ON DELETE CASCADE,
    flow text NOT NULL CHECK (flow IN ('add_mac', 'add_iphone')),
    opened_at bigint NOT NULL,
    opened_by bytea NOT NULL,
    new_device_id bytea,
    new_signing_key bytea,
    new_sealing_key bytea,
    new_platform text,
    proof bytea,
    approver_id bytea,
    approver_signing_key bytea,
    approver_sealing_key bytea,
    sealed_key bytea
);
CREATE INDEX pairing_sessions_account ON pairing_sessions (account_id);
CREATE INDEX pairing_sessions_opened_at ON pairing_sessions (opened_at);

CREATE TABLE records (
    account_id bytea NOT NULL REFERENCES accounts ON DELETE CASCADE,
    record_id bytea NOT NULL,
    version bigint NOT NULL,
    sealed bytea NOT NULL,
    change_seq bigint NOT NULL,
    PRIMARY KEY (account_id, record_id)
);
CREATE INDEX records_change ON records (account_id, change_seq);

CREATE TABLE alert_sets (
    account_id bytea NOT NULL REFERENCES accounts ON DELETE CASCADE,
    calendar_id bytea NOT NULL,
    revision bigint NOT NULL,
    change_seq bigint NOT NULL,
    -- Removals up to this revision have been forgotten. An older copy needs the whole set.
    forgotten_revision bigint NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, calendar_id)
);
CREATE INDEX alert_sets_change ON alert_sets (account_id, change_seq);

CREATE TABLE alerts (
    account_id bytea NOT NULL,
    calendar_id bytea NOT NULL,
    alert_id bytea NOT NULL,
    version bigint NOT NULL,
    send_at bigint NOT NULL,
    expires_at bigint NOT NULL,
    sealed bytea NOT NULL,
    PRIMARY KEY (account_id, calendar_id, alert_id),
    FOREIGN KEY (account_id, calendar_id) REFERENCES alert_sets ON DELETE CASCADE
);
CREATE INDEX alerts_send_at ON alerts (send_at);
CREATE INDEX alerts_expires_at ON alerts (expires_at);
CREATE INDEX alerts_sending ON alerts (account_id, alert_id, send_at);

CREATE TABLE alert_removals (
    account_id bytea NOT NULL,
    calendar_id bytea NOT NULL,
    alert_id bytea NOT NULL,
    revision bigint NOT NULL,
    removed_at bigint NOT NULL,
    PRIMARY KEY (account_id, calendar_id, alert_id),
    FOREIGN KEY (account_id, calendar_id) REFERENCES alert_sets ON DELETE CASCADE
);
CREATE INDEX alert_removals_removed_at ON alert_removals (removed_at);

-- Sendings (an alert at a time) that have come due and were turned into deliveries, which must
-- happen once however often the alert is uploaded.
CREATE TABLE due_alerts (
    account_id bytea NOT NULL REFERENCES accounts ON DELETE CASCADE,
    alert_id bytea NOT NULL,
    send_at bigint NOT NULL,
    expires_at bigint NOT NULL,
    PRIMARY KEY (account_id, alert_id, send_at)
);
CREATE INDEX due_alerts_expires_at ON due_alerts (expires_at);

-- One sending of one alert to one device. The primary key is what allows it only once.
CREATE TABLE deliveries (
    account_id bytea NOT NULL,
    device_id bytea NOT NULL,
    alert_id bytea NOT NULL,
    send_at bigint NOT NULL,
    apns_id bytea NOT NULL CHECK (octet_length(apns_id) = 16),
    expires_at bigint NOT NULL,
    -- `canceled`: the alert was taken out of its set before it was sent.
    state text NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'sent', 'dismissed', 'canceled', 'failed')),
    attempts integer NOT NULL DEFAULT 0,
    next_attempt_at bigint NOT NULL,
    lease_until bigint,
    lease_id bytea,
    -- Set while a request to Apple may be under way. Found on a delivery whose lease has run
    -- out, it means that nobody knows whether Apple got it.
    attempt_started_at bigint,
    PRIMARY KEY (account_id, device_id, alert_id, send_at),
    FOREIGN KEY (account_id, device_id) REFERENCES devices ON DELETE CASCADE
);
-- What a device has waiting, soonest first, so that finding the next few costs the same however
-- many there are.
CREATE INDEX deliveries_waiting ON deliveries (account_id, device_id, next_attempt_at, expires_at)
    WHERE state = 'pending';
CREATE INDEX deliveries_expires_at ON deliveries (expires_at);

-- What unfinished deliveries need of alerts that a rotation replaced.
CREATE TABLE kept_alerts (
    account_id bytea NOT NULL REFERENCES accounts ON DELETE CASCADE,
    alert_id bytea NOT NULL,
    send_at bigint NOT NULL,
    calendar_id bytea NOT NULL,
    version bigint NOT NULL,
    expires_at bigint NOT NULL,
    sealed bytea NOT NULL,
    PRIMARY KEY (account_id, alert_id, send_at)
);
CREATE INDEX kept_alerts_expires_at ON kept_alerts (expires_at);

CREATE TABLE dismissals (
    account_id bytea NOT NULL REFERENCES accounts ON DELETE CASCADE,
    alert_id bytea NOT NULL,
    send_at bigint NOT NULL,
    expires_at bigint NOT NULL,
    change_seq bigint NOT NULL,
    PRIMARY KEY (account_id, alert_id, send_at)
);
CREATE INDEX dismissals_change ON dismissals (account_id, change_seq);
CREATE INDEX dismissals_expires_at ON dismissals (expires_at);

-- Background pushes that wait to be sent. Taking a row deletes it: these are sent at most once.
CREATE TABLE dismiss_pushes (
    push_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    account_id bytea NOT NULL,
    device_id bytea NOT NULL,
    alert_ids bytea[] NOT NULL,
    send_ats bigint[] NOT NULL,
    retry_at bigint NOT NULL,
    attempts integer NOT NULL DEFAULT 0,
    FOREIGN KEY (account_id, device_id) REFERENCES devices ON DELETE CASCADE
);
CREATE INDEX dismiss_pushes_device ON dismiss_pushes (account_id, device_id);

-- At most one per device: later news is merged into the one that waits.
CREATE TABLE sync_pushes (
    account_id bytea NOT NULL,
    device_id bytea NOT NULL,
    calendar_ids bytea[] NOT NULL,
    google boolean NOT NULL,
    -- Goes out at once, even to an iPhone that was sent one a moment ago.
    urgent boolean NOT NULL,
    retry_at bigint NOT NULL,
    attempts integer NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, device_id),
    FOREIGN KEY (account_id, device_id) REFERENCES devices ON DELETE CASCADE
);

CREATE TABLE channels (
    account_id bytea NOT NULL REFERENCES accounts ON DELETE CASCADE,
    channel_id bytea NOT NULL UNIQUE,
    calendar_id bytea NOT NULL,
    token_hash bytea NOT NULL,
    created_by bytea NOT NULL,
    expires_at bigint NOT NULL,
    PRIMARY KEY (account_id, channel_id)
);

-- At most one per account.
CREATE TABLE rotations (
    account_id bytea PRIMARY KEY REFERENCES accounts ON DELETE CASCADE,
    rotation_id bytea NOT NULL,
    device_id bytea NOT NULL,
    expires_at bigint NOT NULL,
    FOREIGN KEY (account_id, device_id) REFERENCES devices ON DELETE CASCADE
);

CREATE TABLE staged_records (
    account_id bytea NOT NULL REFERENCES rotations ON DELETE CASCADE,
    record_id bytea NOT NULL,
    version bigint NOT NULL,
    sealed bytea NOT NULL,
    PRIMARY KEY (account_id, record_id)
);

CREATE TABLE staged_alert_sets (
    account_id bytea NOT NULL REFERENCES rotations ON DELETE CASCADE,
    calendar_id bytea NOT NULL,
    revision bigint NOT NULL,
    PRIMARY KEY (account_id, calendar_id)
);

CREATE TABLE staged_alerts (
    account_id bytea NOT NULL,
    calendar_id bytea NOT NULL,
    alert_id bytea NOT NULL,
    version bigint NOT NULL,
    send_at bigint NOT NULL,
    expires_at bigint NOT NULL,
    sealed bytea NOT NULL,
    PRIMARY KEY (account_id, calendar_id, alert_id),
    FOREIGN KEY (account_id, calendar_id) REFERENCES staged_alert_sets ON DELETE CASCADE
);

-- SHA-256 of a device ID and nonce, so that the table says nothing about who called. That also
-- lets it outlive an account's deletion, without which a recorded request that created the
-- account could be replayed to create it again.
CREATE TABLE request_nonces (
    nonce_hash bytea PRIMARY KEY,
    expires_at bigint NOT NULL
);
CREATE INDEX request_nonces_expires_at ON request_nonces (expires_at);
