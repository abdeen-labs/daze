-- The recovery key in force when the device was removed. A client that finds an unlisted device
-- among those removed under the present key knows that the key has to be replaced.
ALTER TABLE removed_devices ADD COLUMN recovery_login_key bytea;
-- Which key it was for those removed before isn't known. Taking it to be the present one reports
-- too much rather than too little, and a client ignores those that its signed list accounts for.
UPDATE removed_devices SET recovery_login_key = accounts.recovery_login_key
FROM accounts WHERE accounts.account_id = removed_devices.account_id;
ALTER TABLE removed_devices ALTER COLUMN recovery_login_key SET NOT NULL;
