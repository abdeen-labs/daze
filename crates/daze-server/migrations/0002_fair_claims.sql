-- What a device has waiting, soonest first, so that finding the next few costs the same however
-- many there are.
CREATE INDEX deliveries_waiting ON deliveries (account_id, device_id, next_attempt_at, expires_at)
    WHERE state = 'pending';
-- What is being sent.
CREATE INDEX deliveries_leased ON deliveries (account_id)
    WHERE state = 'pending' AND lease_until IS NOT NULL;
