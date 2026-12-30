//! Client-side sync engine for Daze: accounts, pairing, encrypted records, and alerts.
//!
//! Combines `daze_proto` (server wire contract) and `daze_crypto` (end-to-end encryption)
//! into a crash-safe, offline-tolerant client resilient to dropped network responses.
//!
//! # Host responsibilities
//!
//! - a [`daze_core::platform::SecretStore`] storing the Keychain items listed in [`custody`];
//! - a [`StateStore`] backed by the host SQLite database;
//! - a [`RecordSink`] for applying incoming records and an [`AlertPlanner`] for syncing
//!   calendars and planning alerts;
//! - user confirmations wherever documentation notes required prompts in bold.
//!
//! # Module map
//!
//! | Area | Entry points |
//! | --- | --- |
//! | Account lifecycle (create, recover, leave, delete) | [`SyncClient::create_account`] and related methods |
//! | Device pairing | [`pairing`] |
//! | Device list and recovery key | [`SyncClient::devices`], [`SyncClient::replace_recovery_key`] |
//! | Device removal and key rotation | [`removal`] |
//! | Encrypted sync records | [`kinds`], [`records`], [`SyncClient::sync`] |
//! | Scheduled alerts, snoozes, dismissals | [`alerts`], [`handled`] |
//! | Push decryption (main app and notification extension) | [`receive`] |
//! | Google Calendar watch channels | [`channels`] |
//!
//! # Offline key rotation catch-up
//!
//! Every network call first checks the current account key generation. A device that missed
//! one or more rotations fetches the latest wrapped account key sealed to it and migrates
//! local state before continuing, provided the rotating device was already in its trusted
//! roster. Otherwise it fails with [`Error::PairAgain`]; local data remains intact and
//! [`SyncClient::forget`] plus re-pairing restores sync.
//!
//! # Privacy and error invariants
//!
//! No error message or log line ever includes keys, pairing codes, IDs, or user-authored text.

#![forbid(unsafe_code)]

mod account;
pub mod alerts;
pub mod channels;
mod client;
mod content;
mod convert;
pub mod custody;
mod devices;
mod error;
pub mod handled;
pub mod kinds;
pub mod pairing;
pub mod receive;
pub mod records;
pub mod removal;
mod runtime;
pub mod state;
mod suspects;
mod sync;
pub mod transport;

pub use account::{ConfirmedRecoveryKey, RecoveryKeyDraft};
pub use alerts::{AlertPlan, AlertPlanner, AlertToSend, Published, ScheduledAlert};
pub use client::{Membership, SyncClient, ThisDevice};
pub use content::{AlertContent, AlertIds, AlertTime, AlertTiming, AlertedEvent};
pub use daze_crypto::{AddedBy, DeviceId, RecordKind, RosterDevice};
pub use daze_proto::{AlertId, ErrorCode, PushEnvironment};
pub use devices::{DeviceInfo, DeviceList, RecoveryKeyChange, UnlistedDevice};
pub use error::{Error, Result};
pub use handled::{DismissedAlert, FormerAlert, HandledAlert};
pub use pairing::{Invite, InviteProgress, JoinProgress, Joining, ScannedMacCode};
pub use receive::{PushNotice, ReceivedAlert, open_alert, read_push};
pub use records::{Conflict, RecordChange, merge_fields};
pub use removal::{RecoveryAdvice, Removal, RemovalOutcome};
pub use runtime::{BoxFuture, Runtime};
pub use state::{MemoryStateStore, State, StateStore};
pub use sync::{PushOutcome, RecordSink, SyncReport};
pub use transport::{HttpWire, ServerAddress, Wire, WireAnswer, WireError, WireRequest};
