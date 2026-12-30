//! Whole devices, each with the engine, sync and a database, around the real alert server in
//! this process.

#[path = "../../../daze-core/tests/engine_support/mod.rs"]
mod engine_support;
#[path = "../../../daze-core/tests/google/fake.rs"]
#[allow(dead_code)] // The Google source's own tests use the rest.
mod fake;

mod alerts;
mod common;
mod google;
mod icloud;
mod membership;
mod mirroring;
mod privacy;
mod records;
