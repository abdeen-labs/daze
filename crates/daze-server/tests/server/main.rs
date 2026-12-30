//! The whole server against a real Postgres, driven as devices drive it. Only Apple and the
//! clock are replaced. `scripts/test-server.sh` starts a database and runs these.

mod accounts;
mod alert_sets;
mod apns;
mod auth;
mod channels;
mod common;
mod operations;
mod pairing;
mod privacy;
mod records;
mod rotation;
mod sender;
