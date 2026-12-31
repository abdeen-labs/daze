//! Google account management, outbox sync status, and conflict resolution.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde_json::Value;

use super::events::shown_repeat;
use super::{ChangeSet, Core, Engine, Repeat, check_color, check_name, kind, lock};
use crate::error::{Error, Result};
use crate::google::auth::{CALENDARS_SCOPE, SHARING_SCOPE, SignInRequest};
use crate::google::calendars::{Grantee, SharingRule};
use crate::google::edit::Field;
use crate::google::{ProblemKind, event};
use crate::model::{
    AccessRole, Account, AccountId, Calendar, CalendarId, Conference, EventId, EventTime,
    OccurrenceKey, Recurrence, RsvpStatus, SourceKind, TypeDetails, Visibility, WorkPlace,
};
use crate::provider::WriteContext;
use crate::recur::EditScope;
use crate::store::OutboxId;

/// A signed-in account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountItem {
    pub id: AccountId,
    pub source: SourceKind,
    /// Account email address, or `None` while the Keychain is unavailable.
    pub name: Option<String>,
    pub needs_sign_in: bool,
    /// Optional OAuth scopes that the user can withhold during sign-in.
    pub can_manage_calendars: bool,
    pub can_share: bool,
    /// User-facing error from the last calendar list sync.
    pub last_error: Option<String>,
    /// Count of pending local edits that would be lost on sign-out.
    pub unsent: u32,
}

/// Sync state for a single Google calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncStatus {
    pub calendar: CalendarId,
    pub account: Option<AccountId>,
    pub role: AccessRole,
    /// Primary account calendar (cannot be deleted).
    pub is_primary: bool,
    /// Hidden on Google Calendar; not synced until made visible.
    pub is_hidden: bool,
    pub synced_at: Option<Timestamp>,
    /// User-facing error from the last sync.
    pub last_error: Option<String>,
    pub unsent: u32,
}

/// Additional Google-specific metadata for an occurrence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventMore {
    pub details: Option<TypeDetails>,
    /// True if the signed-in user is an attendee and can RSVP.
    pub can_reply: bool,
    /// Comment attached to the user's RSVP.
    pub reply_comment: Option<String>,
    /// True while waiting for Google to provision a requested conference link.
    pub is_meeting_pending: bool,
}

/// A queued edit that requires user resolution (rejection or conflict).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemItem {
    pub id: i64,
    pub calendar: CalendarId,
    /// `None` for calendar-level edits.
    pub event: Option<EventId>,
    pub title: String,
    /// User-facing rejection message; `None` for conflicts.
    pub refused: Option<String>,
    pub conflict: Option<ConflictItem>,
}

/// A field-level conflict between local edits and remote changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictItem {
    /// True if the event was deleted remotely; `fields` then lists local changes.
    pub deleted: bool,
    pub fields: Vec<ConflictItemField>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictItemField {
    pub field: Field,
    pub mine: ConflictText,
    pub theirs: ConflictText,
}

/// One side of a conflicting field. Time fields carry structured [`EventTime`] for locale
/// formatting in the UI.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConflictText {
    pub text: String,
    pub time: Option<EventTime>,
    pub repeat: Option<Repeat>,
}

impl Engine {
    /// Configures the Google OAuth client ID. Must be set before any Google operation.
    pub fn set_google_client_id(&self, id: &str) -> Result<()> {
        self.core.google.auth.set_client_id(id)
    }

    pub fn begin_google_sign_in(&self, account: Option<&AccountId>) -> Result<SignInRequest> {
        self.core.google.auth.begin(account)
    }

    /// Completes OAuth sign-in from the redirect URL and fetches the account's calendar list.
    /// Calendar events are fetched on the next refresh.
    pub async fn complete_google_sign_in(&self, redirect: &str) -> Result<AccountItem> {
        let (core, redirect) = (self.core.clone(), redirect.to_string());
        self.run(async move {
            let account = core.google.auth.complete(&redirect).await?;
            // Keep the account even if the initial calendar list sync fails; the error is saved on it.
            if let Err(error) = core.google.sync_account(&account.id, true).await.1 {
                log::warn!("calendars of account {}: {}", account.id, kind(&error));
            }
            core.announce(ChangeSet {
                settings: true,
                reminders: false,
                ..ChangeSet::ALL
            });
            core.account_item(&account.id)
        })
        .await
    }

    pub fn accounts(&self) -> Result<Vec<AccountItem>> {
        let accounts = self.core.google.accounts()?;
        accounts
            .iter()
            .map(|account| self.core.account_item(&account.id))
            .collect()
    }

    /// Removes an account and its calendars, events, and pending edits from this device.
    /// When `everywhere` is true, also revokes the OAuth grant on Google across all devices.
    pub async fn sign_out(&self, account: &AccountId, everywhere: bool) -> Result<()> {
        let (core, account) = (self.core.clone(), account.clone());
        self.run(async move {
            core.google.sign_out(&account, everywhere).await?;
            core.announce(ChangeSet {
                settings: true,
                reminders: false,
                ..ChangeSet::ALL
            });
            Ok(())
        })
        .await
    }

    /// Pushes pending edits and refreshes the account's calendar list.
    pub async fn refresh_account(&self, account: &AccountId) -> Result<()> {
        let (core, account) = (self.core.clone(), account.clone());
        self.run(async move { core.sync_account(&account, true).await })
            .await?;
        // Pushing pending edits may unblock a waiting cross-calendar move.
        self.send_soon();
        Ok(())
    }

    pub async fn create_google_calendar(
        &self,
        account: &AccountId,
        name: &str,
        color: &str,
    ) -> Result<Calendar> {
        let name = check_name(name)?;
        check_color(color)?;
        let (core, account, color) = (self.core.clone(), account.clone(), color.to_string());
        self.run(async move {
            let zone = core.device().name;
            let made = core
                .google
                .create_calendar(&account, &name, &color, &zone)
                .await?;
            core.announce(ChangeSet {
                settings: true,
                reminders: false,
                ..ChangeSet::CALENDARS
            });
            Ok(core.with_capabilities(made))
        })
        .await
    }

    /// Returns Google's event color palette. Arbitrary colors map to the nearest palette entry.
    pub fn google_event_colors(&self) -> Result<Vec<String>> {
        self.core.google.event_colors()
    }

    // ----- Sharing -----

    pub async fn sharing_rules(&self, calendar: &CalendarId) -> Result<Vec<SharingRule>> {
        let (core, calendar) = (self.core.clone(), self.core.shareable(calendar)?);
        self.run(async move { core.google.sharing(&calendar).await })
            .await
    }

    pub async fn share_calendar(
        &self,
        calendar: &CalendarId,
        grantee: Grantee,
        role: AccessRole,
        notify: bool,
    ) -> Result<SharingRule> {
        let (core, calendar) = (self.core.clone(), self.core.shareable(calendar)?);
        self.run(async move { core.google.share(&calendar, &grantee, role, notify).await })
            .await
    }

    pub async fn change_sharing_rule(
        &self,
        calendar: &CalendarId,
        rule: &str,
        role: AccessRole,
        notify: bool,
    ) -> Result<SharingRule> {
        let (core, calendar) = (self.core.clone(), self.core.shareable(calendar)?);
        let rule = rule.to_string();
        self.run(async move {
            let google = &core.google;
            google.change_sharing(&calendar, &rule, role, notify).await
        })
        .await
    }

    pub async fn remove_sharing_rule(&self, calendar: &CalendarId, rule: &str) -> Result<()> {
        let (core, calendar) = (self.core.clone(), self.core.shareable(calendar)?);
        let rule = rule.to_string();
        self.run(async move { core.google.stop_sharing(&calendar, &rule).await })
            .await
    }

    // ----- Unsent edits -----

    /// Returns sync status for all two-way synced Google calendars.
    pub fn sync_status(&self) -> Result<Vec<SyncStatus>> {
        let unsent = self.core.google.unsent()?;
        let calendars = self.core.calendars()?;
        Ok(calendars
            .into_iter()
            .filter_map(|calendar| {
                let google = calendar.google?;
                Some(SyncStatus {
                    unsent: unsent.get(&calendar.id).copied().unwrap_or(0),
                    calendar: calendar.id,
                    account: calendar.account_id,
                    role: google.role,
                    is_primary: google.primary,
                    is_hidden: google.hidden,
                    synced_at: google.synced_at,
                    last_error: google.last_error,
                })
            })
            .collect())
    }

    /// Returns pending edits awaiting user resolution, oldest first.
    pub fn sync_problems(&self) -> Result<Vec<ProblemItem>> {
        let colors = self.core.google.palette()?;
        let problems = self.core.google.problems()?;
        Ok(problems
            .into_iter()
            .map(|problem| {
                let (refused, conflict) = match problem.kind {
                    ProblemKind::Refused(reason) => (Some(reason), None),
                    ProblemKind::Conflict(conflict) => {
                        let fields = conflict.fields.into_iter().map(|one| ConflictItemField {
                            field: one.field,
                            mine: shown(one.field, &one.mine, &colors),
                            theirs: if conflict.deleted {
                                ConflictText::default()
                            } else {
                                shown(one.field, &one.theirs, &colors)
                            },
                        });
                        let item = ConflictItem {
                            deleted: conflict.deleted,
                            fields: fields.collect(),
                        };
                        (None, Some(item))
                    }
                };
                ProblemItem {
                    id: problem.id.0,
                    calendar: problem.calendar_id,
                    event: problem.event_id,
                    title: problem.title,
                    refused,
                    conflict,
                }
            })
            .collect())
    }

    /// Resolves a field-level conflict by choosing local (`true`) or remote (`false`) per field.
    pub fn resolve_conflict(&self, id: i64, keep_mine: &BTreeMap<Field, bool>) -> Result<()> {
        self.decide(|core| core.google.resolve(OutboxId(id), keep_mine))
    }

    /// Resolves a conflict for a remotely deleted event by restoring it as a new event or
    /// discarding local changes.
    pub fn resolve_deleted_event(&self, id: i64, restore: bool) -> Result<()> {
        self.decide(|core| core.google.resolve_deleted(OutboxId(id), restore))
    }

    /// Retries a previously rejected outbox edit.
    pub fn retry_change(&self, id: i64) -> Result<()> {
        self.decide(|core| core.google.retry(OutboxId(id)))
    }

    /// Discards pending edits for an event and its series, reverting to the server state.
    pub fn discard_change(&self, id: i64) -> Result<()> {
        self.decide(|core| core.google.discard(OutboxId(id)))
    }

    fn decide(&self, decision: impl FnOnce(&Core) -> Result<()>) -> Result<()> {
        {
            let _editing = lock(&self.core.editing);
            decision(&self.core)?;
            self.core.finish_moves()?;
        }
        self.core.announce(ChangeSet::ALL);
        self.send_soon();
        Ok(())
    }

    pub fn event_more(&self, event_id: &EventId, key: &OccurrenceKey) -> Result<EventMore> {
        let located = self.core.locate(event_id, Some(key))?;
        let calendar = self.core.calendar(&located.event.calendar_id)?;
        let is_copy = self.core.check_not_copy(&located).is_err();
        let event = located.event;
        let own = event.attendees.iter().find(|one| one.is_self);
        let meeting = event.conference.as_ref();
        Ok(EventMore {
            can_reply: own.is_some()
                && !is_copy
                && calendar.source == SourceKind::Google
                && calendar.capabilities.edit_events,
            reply_comment: own.and_then(|own| own.comment.clone()),
            is_meeting_pending: meeting.is_some_and(Conference::is_requested),
            details: event.type_details,
        })
    }

    /// Returns the email address of the calendar's account, if available.
    pub fn account_name(&self, calendar: &Calendar) -> Option<String> {
        let account = calendar.account_id.as_ref()?;
        self.core.google.auth.email(account)
    }

    /// Replies to an invitation as the signed-in user. Passing `None` leaves any existing
    /// comment unchanged.
    pub fn reply_to_invitation(
        &self,
        event_id: &EventId,
        key: &OccurrenceKey,
        scope: EditScope,
        rsvp: RsvpStatus,
        comment: Option<&str>,
    ) -> Result<EventId> {
        let core = &self.core;
        let _editing = lock(&core.editing);
        let located = core.locate(event_id, Some(key))?;
        let calendar = core.calendar(&located.event.calendar_id)?;
        core.check_editable(&calendar)?;
        core.check_not_copy(&located)?;
        if calendar.source != SourceKind::Google || located.event.self_rsvp().is_none() {
            return Err(Error::InvalidData(
                "event has no invitation to reply to".to_string(),
            ));
        }
        let zone = core.device().zone;
        let context = WriteContext {
            device_zone: &zone,
            now: (core.clock)(),
            notify_guests: true,
        };
        let google = &core.google;
        let saved = google.reply(&calendar, &located, scope, rsvp, comment, context)?;
        core.announce(ChangeSet::EVENTS);
        self.send_soon();
        Ok(saved)
    }

    /// Sends new edits in the background. If that fails, a refresh tries again.
    pub(super) fn send_soon(&self) {
        let Some(runtime) = &self.runtime else {
            return;
        };
        let core = self.core.clone();
        runtime.spawn(async move {
            // Push outbox edits first so a long-running merge does not delay them.
            core.send_edits().await;
            core.carry_on().await;
        });
    }
}

impl Core {
    pub(super) async fn send_edits(&self) {
        let now = (self.clock)();
        for account in self.google.accounts().unwrap_or_default() {
            let has_some = self.google.has_sendable(&account.id, now);
            if account.needs_sign_in || !has_some.unwrap_or(false) {
                continue;
            }
            let (refreshed, result) = self.google.send(&account.id).await;
            self.announce_refresh(&refreshed);
            if let Err(error) = result {
                log::warn!("edits of account {}: {}", account.id, kind(&error));
            }
        }
    }

    fn account_item(&self, id: &AccountId) -> Result<AccountItem> {
        let account: Account = self
            .store
            .account(id)?
            .ok_or_else(|| Error::NotFound(format!("account {id}")))?;
        let unsent = self.google.unsent()?;
        let calendars = self.store.calendars()?;
        let own = calendars
            .iter()
            .filter(|calendar| calendar.account_id.as_ref() == Some(id));
        let has = |scope: &str| account.granted.iter().any(|one| one == scope);
        Ok(AccountItem {
            name: self.google.auth.email(id),
            can_manage_calendars: has(CALENDARS_SCOPE),
            can_share: has(SHARING_SCOPE),
            unsent: own.filter_map(|calendar| unsent.get(&calendar.id)).sum(),
            id: account.id,
            source: account.source,
            needs_sign_in: account.needs_sign_in,
            last_error: account.last_error,
        })
    }

    fn shareable(&self, id: &CalendarId) -> Result<Calendar> {
        let calendar = self.calendar(id)?;
        if calendar.capabilities.sharing {
            return Ok(calendar);
        }
        Err(Error::ReadOnly(format!("calendar {id} cannot be shared")))
    }

    async fn sync_account(&self, id: &AccountId, force: bool) -> Result<()> {
        let (mut refreshed, result) = self.google.sync_account(id, force).await;
        // Ensure calendar/account views refresh to display the updated error state.
        refreshed.calendar |= result.is_err();
        self.announce_refresh(&refreshed);
        result
    }

    pub(super) async fn sync_due_accounts(&self) -> Result<()> {
        let now = (self.clock)();
        for account in self.google.accounts()? {
            if self.google.account_is_due(&account, now)?
                && let Err(error) = self.sync_account(&account.id, false).await
            {
                log::warn!("account {}: {}", account.id, kind(&error));
            }
        }
        Ok(())
    }

    /// Updates a calendar locally and queues a remote update for Google calendars.
    pub(super) fn change_calendar(
        &self,
        calendar: &Calendar,
        change: impl FnOnce(&mut Calendar),
    ) -> Result<Calendar> {
        if calendar.source != SourceKind::Google {
            return self.store.update_calendar(&calendar.id, change);
        }
        let _editing = lock(&self.editing);
        self.google.update_calendar(calendar, change)
    }
}

/// Formats a conflicting field value for display in the UI.
fn shown(field: Field, value: &Value, colors: &event::Palette) -> ConflictText {
    let text = |text: String| ConflictText {
        text,
        ..ConflictText::default()
    };
    let plain = || value.as_str().unwrap_or_default().to_string();
    match field {
        Field::Title | Field::Location | Field::Link => text(plain()),
        Field::Notes => text(event::read_notes(&plain())),
        Field::Time => {
            let time: Option<EventTime> = serde_json::from_value(value["time"].clone()).ok();
            let rule: Option<Recurrence> =
                serde_json::from_value(value["repeat"].clone()).unwrap_or_default();
            ConflictText {
                text: String::new(),
                repeat: time.as_ref().map(|time| shown_repeat(rule.as_ref(), time)),
                time,
            }
        }
        Field::Guests => {
            let guests = value.as_object().into_iter().flatten();
            let names: Vec<String> = guests
                .map(|(email, optional)| {
                    let note = if *optional == true { " (optional)" } else { "" };
                    format!("{email}{note}")
                })
                .collect();
            text(names.join(", "))
        }
        Field::Reply => {
            let reply = serde_json::from_value(value["reply"].clone());
            let reply = match reply.unwrap_or(RsvpStatus::NeedsAction) {
                RsvpStatus::Accepted => "Yes",
                RsvpStatus::Tentative => "Maybe",
                RsvpStatus::Declined => "No",
                RsvpStatus::NeedsAction => "No reply",
            };
            text(match value["comment"].as_str() {
                Some(comment) => format!("{reply}: {comment}"),
                None => reply.to_string(),
            })
        }
        Field::Alerts => text(match value.as_array() {
            None => "Calendar default".to_string(),
            Some(list) if list.is_empty() => "None".to_string(),
            Some(list) => {
                let each = list.iter().map(|one| {
                    let by_email = if one[0] == "email" { " by email" } else { "" };
                    let unit = if one[1].as_u64() == Some(1) {
                        "minute"
                    } else {
                        "minutes"
                    };
                    format!("{} {unit} before{by_email}", one[1])
                });
                each.collect::<Vec<_>>().join(", ")
            }
        }),
        Field::Meeting => text(match value {
            Value::Null => "None".to_string(),
            Value::Object(_) => "New Google Meet link".to_string(),
            _ => plain(),
        }),
        Field::Availability => text(if *value == true { "Free" } else { "Busy" }.to_string()),
        Field::Visibility => {
            let visibility = serde_json::from_value(value.clone());
            text(
                match visibility.unwrap_or(Visibility::Default) {
                    Visibility::Default => "Calendar default",
                    Visibility::Public => "Public",
                    Visibility::Private | Visibility::Confidential => "Private",
                }
                .to_string(),
            )
        }
        Field::Color => text(match value.as_str() {
            None => "Calendar color".to_string(),
            Some(id) => colors.get(id).cloned().unwrap_or_default(),
        }),
        Field::Attachments => {
            let files = value.as_array().into_iter().flatten();
            let files = files.filter_map(|one| {
                let url = one["url"].as_str()?;
                Some(match one["title"].as_str() {
                    // Join with newlines since attachment titles may contain commas or other separators.
                    Some(title) => format!("{} ({url})", title.replace(['\n', '\r'], " ")),
                    None => url.to_string(),
                })
            });
            text(files.collect::<Vec<_>>().join("\n"))
        }
        Field::Details => {
            let details: Option<TypeDetails> =
                serde_json::from_value(value.clone()).unwrap_or_default();
            text(match details {
                Some(TypeDetails::WorkingLocation(place)) => match place {
                    WorkPlace::Home => "Home".to_string(),
                    WorkPlace::Office { label } => label.unwrap_or_else(|| "Office".to_string()),
                    WorkPlace::Custom { label } => label.unwrap_or_else(|| "Other".to_string()),
                },
                Some(
                    TypeDetails::FocusTime {
                        decline,
                        decline_message,
                        ..
                    }
                    | TypeDetails::OutOfOffice {
                        decline,
                        decline_message,
                    },
                ) => {
                    use crate::model::AutoDecline as D;
                    let declines = match decline {
                        D::Nothing => "Don't decline",
                        D::AllConflicts => "Declines all conflicting meetings",
                        D::NewConflicts => "Declines new conflicting meetings",
                    };
                    match decline_message {
                        Some(message) => format!("{declines}: {message}"),
                        None => declines.to_string(),
                    }
                }
                None => String::new(),
            })
        }
        Field::Status => text(
            match value.as_str() {
                Some("Cancelled") => "Deleted",
                Some("Tentative") => "Tentative",
                _ => "Confirmed",
            }
            .to_string(),
        ),
        // Copy conflicts resolve automatically without prompting the user.
        Field::Mirror => text(String::new()),
    }
}
