//! Google accounts and calendars: signing in, sharing, and what waits to be sent.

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

/// A sign-in that has begun. Open `url` in the system browser (`ASWebAuthenticationSession`
/// with `callback_scheme`, or the default browser with the scheme registered), and pass the
/// address that comes back to `complete_google_sign_in`. It is valid for 30 minutes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SignInView {
    pub url: String,
    pub callback_scheme: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountView {
    pub id: String,
    pub source: CalendarSource,
    /// Its email address. `None` while the Keychain can't be read.
    pub name: Option<String>,
    /// Nothing syncs until the user signs in to it again: pass its ID to
    /// `begin_google_sign_in`. Unsent edits are kept.
    pub needs_sign_in: bool,
    /// The user can withhold these two permissions when signing in.
    pub can_manage_calendars: bool,
    pub can_share: bool,
    /// Why its calendars couldn't be listed, as a sentence to show.
    pub last_error: Option<String>,
    /// Edits that haven't reached Google. Signing out loses them.
    pub unsent_changes: u32,
}

/// How syncing one Google calendar goes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncStatusView {
    pub calendar_id: String,
    pub account_id: Option<String>,
    pub role: AccessRoleView,
    /// The account's own calendar, which can't be deleted.
    pub is_primary: bool,
    /// Taken off the list on Google's site. It isn't synced until it is made visible.
    pub is_hidden: bool,
    pub last_synced_ms: Option<i64>,
    /// Why the last sync failed, `None` when it succeeded. One of a fixed set of sentences to
    /// show as they are.
    pub last_error: Option<String>,
    pub unsent_changes: u32,
}

// ----- Sharing -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AccessRoleView {
    /// Sees when the calendar is busy, and nothing else.
    FreeBusy,
    Reader,
    /// Can change events, but sees private ones only as busy.
    WriterWithoutPrivate,
    Writer,
    /// Can also share and delete the calendar.
    Owner,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum GranteeView {
    /// The whole public.
    Everyone,
    User {
        email: String,
    },
    Group {
        email: String,
    },
    /// Everyone in an organization.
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
    /// Only invitations that arrive after the event was made.
    NewConflicts,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum WorkPlaceView {
    Home,
    Office { label: Option<String> },
    Custom { label: Option<String> },
}

/// The settings of an event that is more than an ordinary one.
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

/// What an event can have beyond its draft. `None` leaves something as it is. Setting
/// something the calendar's capabilities don't have fails with `ReadOnly`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventExtras {
    /// Everyone invited apart from the user and the organizer. Whoever is missing is no
    /// longer invited. Those who stay keep their replies.
    #[uniffi(default = None)]
    pub guests: Option<Vec<GuestInput>>,
    /// `true` asks for a Google Meet link if there is no link, `false` removes it.
    #[uniffi(default = None)]
    pub meeting: Option<bool>,
    /// Links to files, at most 25.
    #[uniffi(default = None)]
    pub attachments: Option<Vec<AttachmentView>>,
    /// Makes a new event focus time, time away or a working location, or changes the settings
    /// of one that is. An event can't become another kind later.
    #[uniffi(default = None)]
    pub details: Option<TypeDetailsView>,
    /// Whether Google emails the guests about the change.
    #[uniffi(default = true)]
    pub notify_guests: bool,
}

/// What an occurrence has beyond its `EventDetail`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventMoreView {
    pub details: Option<TypeDetailsView>,
    /// The user is a guest, and `reply_to_invitation` works.
    pub can_reply: bool,
    pub reply_comment: Option<String>,
    /// A meeting link was asked for and Google hasn't made it yet.
    pub is_meeting_pending: bool,
}

// ----- What the user has to decide ---------------------------------------------------------

/// The parts of an event that are compared and sent on their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FieldView {
    Title,
    /// Start, end and repeat rule together, since each depends on the others.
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

/// One side of a conflict.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConflictValueView {
    /// Empty when there is nothing, and for `Time`. For `Color` it is `#RRGGBB` or a phrase.
    pub text: String,
    /// Set for `Time`, for the app to write in the user's own format.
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
    /// The same fields were changed here and elsewhere. Settle it with `resolve_conflict`,
    /// giving a choice for each. Fields changed on one side only aren't listed; both
    /// changes are kept.
    Conflict { fields: Vec<ConflictFieldView> },
    /// The event was deleted elsewhere after `fields` were changed here. Settle it with
    /// `resolve_deleted_event`.
    Deleted { fields: Vec<ConflictFieldView> },
    /// Google refused the change. `reason` is a sentence to show. Offer `retry_change` and
    /// `discard_change`.
    Refused { reason: String },
}

/// A change that waits for the user. Until they decide, their version is shown and nothing is
/// lost, and other events sync as usual.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProblemView {
    pub id: i64,
    pub calendar_id: String,
    /// `None` when it is about the calendar itself.
    pub event_id: Option<String>,
    /// The event's or calendar's name.
    pub title: String,
    pub kind: ProblemKindView,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FieldChoice {
    pub field: FieldView,
    /// `true` keeps this device's version, `false` takes Google's.
    pub keep_mine: bool,
}

// ----- Between the two sides ---------------------------------------------------------------

same_cases! {
    m::AccessRole => AccessRoleView { FreeBusy, Reader, WriterWithoutPrivate, Writer, Owner }
    m::AutoDecline => AutoDeclineView { Nothing, AllConflicts, NewConflicts }
    Field => FieldView {
        Title, Time, Location, Notes, Link, Guests, Reply, Alerts, Meeting, Availability,
        Visibility, Color, Attachments, Details, Status,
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
    /// A calendar with the name of its account, which isn't stored with it.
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
    /// Gives the engine the OAuth client ID that Google issued for this app, such as
    /// `123-abc.apps.googleusercontent.com`. Call it right after `open`; until then Google
    /// calendars don't sync. A copy of the app without one can leave it out.
    pub fn set_google_client_id(&self, client_id: String) -> Result<(), DazeError> {
        self.engine
            .set_google_client_id(&client_id)
            .map_err(bad_input)
    }

    /// Starts signing in. Pass the ID of an account that needs signing in to again, or `None`
    /// to add one.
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

    /// The colors a single event can have on Google, as `#RRGGBB`. Another color becomes the
    /// nearest of these. Empty until an account has synced.
    pub fn google_event_colors(&self) -> Result<Vec<String>, DazeError> {
        self.engine.google_event_colors().map_err(bad_input)
    }

    /// One entry for each Google calendar.
    pub fn sync_status(&self) -> Result<Vec<SyncStatusView>, DazeError> {
        Ok(each(self.engine.sync_status().map_err(bad_input)?))
    }

    /// Changes that wait for the user, oldest first.
    pub fn sync_problems(&self) -> Result<Vec<ProblemView>, DazeError> {
        Ok(each(self.engine.sync_problems().map_err(bad_input)?))
    }

    /// Settles a `Conflict` with a choice for every field it lists.
    pub fn resolve_conflict(&self, id: i64, choices: Vec<FieldChoice>) -> Result<(), DazeError> {
        let choices: BTreeMap<Field, bool> = choices
            .into_iter()
            .map(|choice| (choice.field.into(), choice.keep_mine))
            .collect();
        self.engine
            .resolve_conflict(id, &choices)
            .map_err(bad_input)
    }

    /// Settles a `Deleted` problem. `restore` creates the event anew with this device's
    /// version, which gives it another ID; otherwise it stays deleted.
    pub fn resolve_deleted_event(&self, id: i64, restore: bool) -> Result<(), DazeError> {
        self.engine
            .resolve_deleted_event(id, restore)
            .map_err(bad_input)
    }

    /// Sends a refused change again.
    pub fn retry_change(&self, id: i64) -> Result<(), DazeError> {
        self.engine.retry_change(id).map_err(bad_input)
    }

    /// Gives up all unsent changes to this event and the rest of its series, and shows what
    /// Google has.
    pub fn discard_change(&self, id: i64) -> Result<(), DazeError> {
        self.engine.discard_change(id).map_err(bad_input)
    }

    /// `save_event`, together with what only some calendars support.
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

    /// The signed-in person's reply to an invitation, to one occurrence or to all of them.
    /// `ThisAndFollowing` is refused, because Google has no such reply. `comment` of `None`
    /// leaves an earlier comment, and an empty one removes it. Returns the ID of the event
    /// that now holds the reply.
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
    /// Finishes signing in with the whole address the browser was sent to, and lists the
    /// account's calendars. Call `refresh_due_calendars` afterwards for their events.
    pub async fn complete_google_sign_in(
        &self,
        redirect_url: String,
    ) -> Result<AccountView, DazeError> {
        let account = self.engine.complete_google_sign_in(&redirect_url).await;
        Ok(account.map_err(bad_input)?.into())
    }

    /// Removes an account from this device, with its calendars, events and unsent changes.
    /// `everywhere` first asks Google to end Daze's access to it, which signs it out on the
    /// user's other devices too; if that fails, nothing is removed.
    pub async fn sign_out(&self, account_id: String, everywhere: bool) -> Result<(), DazeError> {
        Ok(self.engine.sign_out(&account_id.into(), everywhere).await?)
    }

    /// Sends unsent changes and reads the account's list of calendars now, without waiting
    /// for the next try. Call it when the network returns.
    pub async fn refresh_account(&self, account_id: String) -> Result<(), DazeError> {
        Ok(self.engine.refresh_account(&account_id.into()).await?)
    }

    /// Creates a calendar on Google. Needs a connection.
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

    /// Who a calendar is shared with. This and the next three need a connection, and a
    /// calendar whose capabilities have `sharing`.
    pub async fn sharing_rules(
        &self,
        calendar_id: String,
    ) -> Result<Vec<SharingRuleView>, DazeError> {
        Ok(each(self.engine.sharing_rules(&calendar_id.into()).await?))
    }

    /// Shares a calendar. With `notify`, Google emails them about it.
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
