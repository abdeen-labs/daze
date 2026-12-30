//! The device side of Daze's alert server: accounts, pairing, encrypted records and alerts.
//!
//! The contract with the server is `daze_proto`, and the encryption is `daze_crypto`. This
//! crate puts the two together, carries out what they leave to "the app", and survives lost
//! answers, being offline and being killed at any moment.
//!
//! # What the app supplies
//!
//! - a [`daze_core::platform::SecretStore`], for the items [`custody`] lists;
//! - a [`StateStore`] over its database;
//! - a [`RecordSink`] that takes over changed records, and an [`AlertPlanner`] that syncs a
//!   calendar and plans its alerts;
//! - the user's answers, wherever the documentation says to ask or show something in bold.
//!
//! # Where to start
//!
//! | For | See |
//! | --- | --- |
//! | creating, recovering, leaving and deleting an account | [`SyncClient::create_account`] and the methods after it |
//! | adding a device | [`pairing`] |
//! | the device list and the recovery key | [`SyncClient::devices`], [`SyncClient::replace_recovery_key`] |
//! | removing a device | [`removal`] |
//! | rules, settings and local calendars | [`kinds`], [`records`], [`SyncClient::sync`] |
//! | alerts | [`alerts`], [`handled`] |
//! | pushes, also in the notification extension | [`receive`] |
//! | Google's change notices | [`channels`] |
//!
//! # A device that was away
//!
//! Every call first asks which account key is current. A device that missed a rotation gets the
//! new key, encrypted to it by the device that did the removal, and moves everything over
//! before going on. It can also have missed several: only the latest key counts, as long as
//! this device already knew the one that made it. If not, nobody can vouch for it, and the call
//! fails with [`Error::PairAgain`]. Local data stays, and after [`SyncClient::forget`] and a new
//! pairing everything is as before.
//!
//! # Errors
//!
//! Nothing that has gone wrong is ever kept quiet, except where a comment says why. No error
//! and no line in the log contains a key, a code, an ID or anything the user wrote.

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
