//! Google account sign-in, calendar sharing, and sync conflict resolution.

use std::collections::BTreeMap;

use daze_core::engine as core;
use daze_core::google::auth::SignInRequest;
use daze_core::google::calendars::{Grantee, SharingRule};
use daze_core::google::edit::Field;
use daze_core::model as m;
use jiff::Timestamp;

use crate::convert::{each, key, same_cases};
use crate::engine::DazeEngine;
use crate::error::{DazeError, bad_input};
use crate::types::*;

// ----- Accounts ----------------------------------------------------------------------------

/// Active Google OAuth sign-in flow. Open `url` in `ASWebAuthenticationSession`
/// (using `callback_scheme`) or the system browser, and pass the resulting redirect
/// URL to `complete_google_sign_in`. Expires after 30 minutes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SignInView {
    pub url: String,
    pub callback_scheme: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountView {
    pub id: String,
    pub source: CalendarSource,
    /// Account email address, or `None` while Keychain is unavailable.
    pub name: Option<String>,
    /// True when re-authentication is required via `begin_google_sign_in(Some(id))`.
    /// Unsent local edits are preserved until re-authenticated.
    pub needs_sign_in: bool,
    /// Optional OAuth permissions that the user may withhold during sign-in.
    pub can_manage_calendars: bool,
    pub can_share: bool,
    /// User-facing error sentence if listing calendars failed.
    pub last_error: Option<String>,
    /// Number of local edits not yet uploaded to Google. Signing out discards them.
    pub unsent_changes: u32,
}

/// Sync state for a single Google calendar.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncStatusView {
    pub calendar_id: String,
    pub account_id: Option<String>,
    pub role: AccessRoleView,
    /// True for the account's primary calendar, which cannot be deleted.
    pub is_primary: bool,
    /// Hidden in Google Calendar settings; not synced until unhidden.
    pub is_hidden: bool,
    pub last_synced_ms: Option<i64>,
    /// User-facing error sentence from the last failed sync, or `None` on success.
    pub last_error: Option<String>,
    pub unsent_changes: u32,
}

// ----- Sharing -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AccessRoleView {
    /// Sees free/busy availability only.
    FreeBusy,
    Reader,
    /// Can edit events, but sees private events as free/busy only.
    WriterWithoutPrivate,
    Writer,
    /// Full access, including sharing and deletion.
    Owner,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum GranteeView {
    /// Public access.
    Everyone,
    User {
        email: String,
    },
    Group {
        email: String,
    },
    /// All users in a Google Workspace domain.
    Domain {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SharingRuleView {
    pub id: String,
    pub grantee: GranteeView,
    pub role: AccessRoleView,
}

// ----- Events ------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AutoDeclineView {
    Nothing,
    AllConflicts,
    /// Declines only invitations received after the event was created.
    NewConflicts,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum WorkPlaceView {
    Home,
    Office { label: Option<String> },
    Custom { label: Option<String> },
}

/// Type-specific settings for non-default Google event types.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TypeDetailsView {
    FocusTime {
        decline: AutoDeclineView,
        decline_message: Option<String>,
        do_not_disturb: bool,
    },
    OutOfOffice {
        decline: AutoDeclineView,
        decline_message: Option<String>,
    },
    WorkingLocation {
        place: WorkPlaceView,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GuestInput {
    pub email: String,
    pub name: Option<String>,
    pub is_optional: bool,
}

/// Optional provider-specific fields beyond `EventDraft`. `None` leaves the field
/// unchanged. Setting a field unsupported by the calendar fails with `ReadOnly`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventExtras {
    /// Full list of invited guests excluding the current user and organizer.
    /// Omitted guests are uninvited; retained guests keep their RSVP status.
    #[uniffi(default = None)]
    pub guests: Option<Vec<GuestInput>>,
    /// `true` requests a Google Meet link if none exists; `false` removes it.
    #[uniffi(default = None)]
    pub meeting: Option<bool>,
    /// Complete list of file attachments (maximum 25). Omitted attachments are removed;
    /// retained ones preserve provider metadata, and `title: None` keeps the existing title.
    #[uniffi(default = None)]
    pub attachments: Option<Vec<AttachmentView>>,
    /// Sets the event type on creation or updates type-specific settings.
    /// An existing event's type cannot be changed.
    #[uniffi(default = None)]
    pub details: Option<TypeDetailsView>,
    /// Whether Google sends email notifications to guests. Ask the user first when
    /// `save_notice` returns an optional notice.
    #[uniffi(default = false)]
    pub notify_guests: bool,
}

/// Provider-specific occurrence details beyond `EventDetail`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventMoreView {
    pub details: Option<TypeDetailsView>,
    /// True when the current user is an attendee and can call `reply_to_invitation`.
    pub can_reply: bool,
    pub reply_comment: Option<String>,
    /// True when a conference link was requested and Google has not generated it yet.
    pub is_meeting_pending: bool,
}

// ----- Sync conflict resolution ------------------------------------------------------------

/// Event fields tracked independently for conflict detection and patching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FieldView {
    Title,
    /// Start, end, and recurrence rule grouped together because they are interdependent.
    Time,
    Location,
    Notes,
    Link,
    Guests,
    Reply,
    Alerts,
    Meeting,
    Availability,
    Visibility,
    Color,
    Attachments,
    Details,
    Status,
}

/// One side of a field-level conflict.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConflictValueView {
    /// Display text; empty when unset or for `Time`. For `Color`, `#RRGGBB` or a label. Guests
    /// are comma-separated (`", "`) and attachments are newline-separated.
    pub text: String,
    /// Populated for `Time` so the UI can format it in the user's locale.
    pub time: Option<EventTimeView>,
    pub repeat: Option<RepeatView>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConflictFieldView {
    pub field: FieldView,
    pub mine: ConflictValueView,
    pub theirs: ConflictValueView,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ProblemKindView {
    /// Both local and remote modified these fields. Resolve via `resolve_conflict` with
    /// a choice for each listed field; non-conflicting changes on either side are preserved.
    Conflict { fields: Vec<ConflictFieldView> },
    /// Event was deleted remotely after local edits to `fields`. Resolve via
    /// `resolve_deleted_event`.
    Deleted { fields: Vec<ConflictFieldView> },
    /// Google rejected the change. `reason` is user-facing; offer `retry_change` and
    /// `discard_change`.
    Refused { reason: String },
}

/// A sync problem awaiting user resolution. The local version remains displayed and
/// intact while other events continue syncing normally.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProblemView {
    pub id: i64,
    pub calendar_id: String,
    /// `None` for calendar-level problems.
    pub event_id: Option<String>,
    /// Event or calendar title.
    pub title: String,
    pub kind: ProblemKindView,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FieldChoice {
    pub field: FieldView,
    /// `true` keeps the local value; `false` accepts Google's value.
    pub keep_mine: bool,
}

// ----- Conversions -------------------------------------------------------------------------

same_cases! {
    m::AccessRole => AccessRoleView { FreeBusy, Reader, WriterWithoutPrivate, Writer, Owner }
    m::AutoDecline => AutoDeclineView { Nothing, AllConflicts, NewConflicts }
}

impl From<Field> for FieldView {
    fn from(field: Field) -> Self {
        match field {
            Field::Title => Self::Title,
            Field::Time => Self::Time,
            Field::Location => Self::Location,
            Field::Notes => Self::Notes,
            Field::Link => Self::Link,
            Field::Guests => Self::Guests,
            Field::Reply => Self::Reply,
            Field::Alerts => Self::Alerts,
            Field::Meeting => Self::Meeting,
            Field::Availability => Self::Availability,
            Field::Visibility => Self::Visibility,
            Field::Color => Self::Color,
            Field::Attachments => Self::Attachments,
            Field::Details => Self::Details,
            // `Field::Mirror` only appears on engine-managed mirrored copies, which never surface
            // edit conflicts to the UI.
            Field::Status | Field::Mirror => Self::Status,
        }
    }
}

impl From<FieldView> for Field {
    fn from(field: FieldView) -> Self {
        match field {
            FieldView::Title => Self::Title,
            FieldView::Time => Self::Time,
            FieldView::Location => Self::Location,
            FieldView::Notes => Self::Notes,
            FieldView::Link => Self::Link,
            FieldView::Guests => Self::Guests,
            FieldView::Reply => Self::Reply,
            FieldView::Alerts => Self::Alerts,
            FieldView::Meeting => Self::Meeting,
            FieldView::Availability => Self::Availability,
            FieldView::Visibility => Self::Visibility,
            FieldView::Color => Self::Color,
            FieldView::Attachments => Self::Attachments,
            FieldView::Details => Self::Details,
            FieldView::Status => Self::Status,
        }
    }
}

impl From<SignInRequest> for SignInView {
    fn from(request: SignInRequest) -> Self {
        Self {
            url: request.url,
            callback_scheme: request.callback_scheme,
        }
    }
}

impl From<core::AccountItem> for AccountView {
    fn from(account: core::AccountItem) -> Self {
        Self {
            id: account.id.0,
            source: account.source.into(),
            name: account.name,
            needs_sign_in: account.needs_sign_in,
            can_manage_calendars: account.can_manage_calendars,
            can_share: account.can_share,
            last_error: account.last_error,
            unsent_changes: account.unsent,
        }
    }
}

impl From<core::SyncStatus> for SyncStatusView {
    fn from(status: core::SyncStatus) -> Self {
        Self {
            calendar_id: status.calendar.0,
            account_id: status.account.map(|id| id.0),
            role: status.role.into(),
            is_primary: status.is_primary,
            is_hidden: status.is_hidden,
            last_synced_ms: status.synced_at.map(Timestamp::as_millisecond),
            last_error: status.last_error,
            unsent_changes: status.unsent,
        }
    }
}

impl From<Grantee> for GranteeView {
    fn from(grantee: Grantee) -> Self {
        match grantee {
            Grantee::Everyone => Self::Everyone,
            Grantee::User(email) => Self::User { email },
            Grantee::Group(email) => Self::Group { email },
            Grantee::Domain(name) => Self::Domain { name },
        }
    }
}

impl From<GranteeView> for Grantee {
    fn from(grantee: GranteeView) -> Self {
        match grantee {
            GranteeView::Everyone => Self::Everyone,
            GranteeView::User { email } => Self::User(email),
            GranteeView::Group { email } => Self::Group(email),
            GranteeView::Domain { name } => Self::Domain(name),
        }
    }
}

impl From<SharingRule> for SharingRuleView {
    fn from(rule: SharingRule) -> Self {
        Self {
            id: rule.id,
            grantee: rule.grantee.into(),
            role: rule.role.into(),
        }
    }
}

impl From<m::TypeDetails> for TypeDetailsView {
    fn from(details: m::TypeDetails) -> Self {
        match details {
            m::TypeDetails::FocusTime {
                decline,
                decline_message,
                do_not_disturb,
            } => Self::FocusTime {
                decline: decline.into(),
                decline_message,
                do_not_disturb,
            },
            m::TypeDetails::OutOfOffice {
                decline,
                decline_message,
            } => Self::OutOfOffice {
                decline: decline.into(),
                decline_message,
            },
            m::TypeDetails::WorkingLocation(place) => Self::WorkingLocation {
                place: match place {
                    m::WorkPlace::Home => WorkPlaceView::Home,
                    m::WorkPlace::Office { label } => WorkPlaceView::Office { label },
                    m::WorkPlace::Custom { label } => WorkPlaceView::Custom { label },
                },
            },
        }
    }
}

impl From<TypeDetailsView> for m::TypeDetails {
    fn from(details: TypeDetailsView) -> Self {
        match details {
            TypeDetailsView::FocusTime {
                decline,
                decline_message,
                do_not_disturb,
            } => Self::FocusTime {
                decline: decline.into(),
                decline_message,
                do_not_disturb,
            },
            TypeDetailsView::OutOfOffice {
                decline,
                decline_message,
            } => Self::OutOfOffice {
                decline: decline.into(),
                decline_message,
            },
            TypeDetailsView::WorkingLocation { place } => Self::WorkingLocation(match place {
                WorkPlaceView::Home => m::WorkPlace::Home,
                WorkPlaceView::Office { label } => m::WorkPlace::Office { label },
                WorkPlaceView::Custom { label } => m::WorkPlace::Custom { label },
            }),
        }
    }
}

impl From<EventExtras> for core::EventExtras {
    fn from(extras: EventExtras) -> Self {
        let guest = |guest: GuestInput| core::Guest {
            email: guest.email,
            name: guest.name,
            is_optional: guest.is_optional,
        };
        let attachment = |file: AttachmentView| m::Attachment {
            url: file.url,
            title: file.title,
            mime_type: None,
        };
        Self {
            guests: extras
                .guests
                .map(|all| all.into_iter().map(guest).collect()),
            meeting: extras.meeting,
            attachments: extras
                .attachments
                .map(|all| all.into_iter().map(attachment).collect()),
            details: extras.details.map(Into::into),
            notify_guests: extras.notify_guests,
        }
    }
}

impl From<core::EventMore> for EventMoreView {
    fn from(more: core::EventMore) -> Self {
        Self {
            details: more.details.map(Into::into),
            can_reply: more.can_reply,
            reply_comment: more.reply_comment,
            is_meeting_pending: more.is_meeting_pending,
        }
    }
}

impl From<core::ConflictText> for ConflictValueView {
    fn from(value: core::ConflictText) -> Self {
        Self {
            text: value.text,
            time: value.time.map(Into::into),
            repeat: value.repeat.map(Into::into),
        }
    }
}

impl From<core::ConflictItemField> for ConflictFieldView {
    fn from(field: core::ConflictItemField) -> Self {
        Self {
            field: field.field.into(),
            mine: field.mine.into(),
            theirs: field.theirs.into(),
        }
    }
}

impl From<core::ProblemItem> for ProblemView {
    fn from(problem: core::ProblemItem) -> Self {
        Self {
            id: problem.id,
            calendar_id: problem.calendar.0,
            event_id: problem.event.map(|id| id.0),
            title: problem.title,
            kind: match problem.conflict {
                None => ProblemKindView::Refused {
                    reason: problem.refused.unwrap_or_default(),
                },
                Some(conflict) if conflict.deleted => ProblemKindView::Deleted {
                    fields: each(conflict.fields),
                },
                Some(conflict) => ProblemKindView::Conflict {
                    fields: each(conflict.fields),
                },
            },
        }
    }
}

impl DazeEngine {
    /// Builds a `CalendarView` populated with its account name.
    pub(crate) fn shown(&self, calendar: m::Calendar) -> CalendarView {
        let account_name = self.engine.account_name(&calendar);
        CalendarView {
            account_name,
            ..calendar.into()
        }
    }
}

#[uniffi::export]
impl DazeEngine {
    /// Sets the Google OAuth client ID (e.g. `123-abc.apps.googleusercontent.com`).
    /// Call right after `open`; Google calendars do not sync until set. Optional for
    /// builds without Google integration.
    pub fn set_google_client_id(&self, client_id: String) -> Result<(), DazeError> {
        self.engine
            .set_google_client_id(&client_id)
            .map_err(bad_input)
    }

    /// Starts Google OAuth sign-in. Pass an existing `account_id` to re-authenticate,
    /// or `None` to add a new account.
    pub fn begin_google_sign_in(
        &self,
        account_id: Option<String>,
    ) -> Result<SignInView, DazeError> {
        let id = account_id.map(m::AccountId);
        let request = self.engine.begin_google_sign_in(id.as_ref());
        Ok(request.map_err(bad_input)?.into())
    }

    pub fn accounts(&self) -> Result<Vec<AccountView>, DazeError> {
        Ok(each(self.engine.accounts().map_err(bad_input)?))
    }

    /// Returns the Google event color palette as `#RRGGBB` strings (other colors snap
    /// to the nearest entry). Empty until an account has synced.
    pub fn google_event_colors(&self) -> Result<Vec<String>, DazeError> {
        self.engine.google_event_colors().map_err(bad_input)
    }

    /// Returns sync status for each Google calendar.
    pub fn sync_status(&self) -> Result<Vec<SyncStatusView>, DazeError> {
        Ok(each(self.engine.sync_status().map_err(bad_input)?))
    }

    /// Returns unresolved sync problems, oldest first.
    pub fn sync_problems(&self) -> Result<Vec<ProblemView>, DazeError> {
        Ok(each(self.engine.sync_problems().map_err(bad_input)?))
    }

    /// Resolves a `Conflict` problem with a choice for every conflicting field.
    pub fn resolve_conflict(&self, id: i64, choices: Vec<FieldChoice>) -> Result<(), DazeError> {
        let choices: BTreeMap<Field, bool> = choices
            .into_iter()
            .map(|choice| (choice.field.into(), choice.keep_mine))
            .collect();
        self.engine
            .resolve_conflict(id, &choices)
            .map_err(bad_input)
    }

    /// Resolves a `Deleted` problem. When `restore` is `true`, recreates the event with
    /// local changes under a new ID; otherwise accepts the remote deletion.
    pub fn resolve_deleted_event(&self, id: i64, restore: bool) -> Result<(), DazeError> {
        self.engine
            .resolve_deleted_event(id, restore)
            .map_err(bad_input)
    }

    /// Re-queues a refused change for retry.
    pub fn retry_change(&self, id: i64) -> Result<(), DazeError> {
        self.engine.retry_change(id).map_err(bad_input)
    }

    /// Discards all unsent local changes for this event and its series, reverting to
    /// Google's state.
    pub fn discard_change(&self, id: i64) -> Result<(), DazeError> {
        self.engine.discard_change(id).map_err(bad_input)
    }

    /// Like `save_event`, plus provider-specific extras.
    pub fn save_event_with_extras(
        &self,
        draft: EventDraft,
        extras: EventExtras,
        scope: EditScope,
    ) -> Result<String, DazeError> {
        let draft = draft.try_into()?;
        let saved = self
            .engine
            .save_event_with(&draft, &extras.into(), scope.into());
        Ok(saved.map_err(bad_input)?.0)
    }

    pub fn event_more(&self, event_id: String, key: String) -> Result<EventMoreView, DazeError> {
        let more = self.engine.event_more(&event_id.into(), &self::key(&key)?);
        Ok(more.map_err(bad_input)?.into())
    }

    /// Sends the signed-in user's RSVP reply for one occurrence or the entire series.
    /// `ThisAndFollowing` is rejected because Google does not support it. Passing `None`
    /// for `comment` preserves any existing comment; an empty string clears it. Returns
    /// the ID of the updated event.
    pub fn reply_to_invitation(
        &self,
        event_id: String,
        key: String,
        scope: EditScope,
        reply: RsvpView,
        comment: Option<String>,
    ) -> Result<String, DazeError> {
        let saved = self.engine.reply_to_invitation(
            &event_id.into(),
            &self::key(&key)?,
            scope.into(),
            reply.into(),
            comment.as_deref(),
        );
        Ok(saved.map_err(bad_input)?.0)
    }
}

#[uniffi::export]
impl DazeEngine {
    /// Completes Google OAuth sign-in using the full redirect URL and fetches the
    /// account's calendar list. Call `refresh_due_calendars` afterward to fetch events.
    pub async fn complete_google_sign_in(
        &self,
        redirect_url: String,
    ) -> Result<AccountView, DazeError> {
        let account = self.engine.complete_google_sign_in(&redirect_url).await;
        Ok(account.map_err(bad_input)?.into())
    }

    /// Removes an account and its calendars, events, and unsent edits from this device.
    /// When `everywhere` is `true`, revokes the OAuth grant with Google first (signing out
    /// all devices); if revocation fails, nothing is removed locally.
    pub async fn sign_out(&self, account_id: String, everywhere: bool) -> Result<(), DazeError> {
        Ok(self.engine.sign_out(&account_id.into(), everywhere).await?)
    }

    /// Flushes unsent changes and refreshes the account's calendar list immediately.
    /// Call when network connectivity returns.
    pub async fn refresh_account(&self, account_id: String) -> Result<(), DazeError> {
        Ok(self.engine.refresh_account(&account_id.into()).await?)
    }

    /// Creates a new Google calendar. Requires network connectivity.
    pub async fn create_google_calendar(
        &self,
        account_id: String,
        name: String,
        color: String,
    ) -> Result<CalendarView, DazeError> {
        let made = self
            .engine
            .create_google_calendar(&account_id.into(), &name, &color)
            .await;
        Ok(self.shown(made.map_err(bad_input)?))
    }

    /// Lists sharing rules for a calendar. This and the sharing mutation methods below
    /// require network connectivity and `capabilities.sharing`.
    pub async fn sharing_rules(
        &self,
        calendar_id: String,
    ) -> Result<Vec<SharingRuleView>, DazeError> {
        Ok(each(self.engine.sharing_rules(&calendar_id.into()).await?))
    }

    /// Adds a sharing rule. When `notify` is `true`, Google emails the grantee.
    pub async fn share_calendar(
        &self,
        calendar_id: String,
        grantee: GranteeView,
        role: AccessRoleView,
        notify: bool,
    ) -> Result<SharingRuleView, DazeError> {
        let rule = self
            .engine
            .share_calendar(&calendar_id.into(), grantee.into(), role.into(), notify)
            .await;
        Ok(rule?.into())
    }

    pub async fn change_sharing_rule(
        &self,
        calendar_id: String,
        rule_id: String,
        role: AccessRoleView,
        notify: bool,
    ) -> Result<SharingRuleView, DazeError> {
        let rule = self
            .engine
            .change_sharing_rule(&calendar_id.into(), &rule_id, role.into(), notify)
            .await;
        Ok(rule?.into())
    }

    pub async fn remove_sharing_rule(
        &self,
        calendar_id: String,
        rule_id: String,
    ) -> Result<(), DazeError> {
        Ok(self
            .engine
            .remove_sharing_rule(&calendar_id.into(), &rule_id)
            .await?)
    }
}
