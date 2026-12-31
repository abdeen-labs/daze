//! Google calendar list sync, calendar creation, and ACL sharing.

use jiff::Timestamp;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::task::block_in_place;

use super::edit::Op;
use super::event::{self, Palette, merge_alerts};
use super::http::{ApiError, ApiResult};
use super::queue::Queue;
use super::{FULL_LIST_EVERY, GoogleProvider, PALETTE, capabilities, lock};
use crate::error::{Error, Result};
use crate::model::{
    AccessRole, Account, AccountId, AlertDefaults, Calendar, CalendarId, Capabilities, GoogleState,
    SourceKind,
};

const FALLBACK_COLOR: &str = "#4285F4";

/// Returns black or white foreground hex contrasting with `color` (Google requires both).
pub(super) fn readable_on(color: &str) -> &'static str {
    let part = |at: usize| {
        color
            .get(at..at + 2)
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .unwrap_or(0)
    };
    let brightness = part(1) * 299 + part(3) * 587 + part(5) * 114;
    if brightness > 150_000 {
        "#000000"
    } else {
        "#FFFFFF"
    }
}

fn read_role(role: &Value) -> Option<AccessRole> {
    Some(match role.as_str()? {
        "freeBusyReader" => AccessRole::FreeBusy,
        "reader" => AccessRole::Reader,
        "writerWithoutPrivateAccess" => AccessRole::WriterWithoutPrivate,
        "writer" => AccessRole::Writer,
        "owner" => AccessRole::Owner,
        _ => return None,
    })
}

fn write_role(role: AccessRole) -> &'static str {
    match role {
        AccessRole::FreeBusy => "freeBusyReader",
        AccessRole::Reader => "reader",
        AccessRole::WriterWithoutPrivate => "writerWithoutPrivateAccess",
        AccessRole::Writer => "writer",
        AccessRole::Owner => "owner",
    }
}

/// Target principal for a Google Calendar sharing rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grantee {
    /// Public access (anyone, signed in or not).
    Everyone,
    User(String),
    Group(String),
    Domain(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharingRule {
    pub id: String,
    pub grantee: Grantee,
    pub role: AccessRole,
}

fn read_rule(rule: &Value) -> Option<SharingRule> {
    let scope = &rule["scope"];
    let value = || event::text(&scope["value"]);
    Some(SharingRule {
        id: event::text(&rule["id"])?,
        grantee: match scope["type"].as_str()? {
            "default" => Grantee::Everyone,
            "user" => Grantee::User(value()?),
            "group" => Grantee::Group(value()?),
            "domain" => Grantee::Domain(value()?),
            _ => return None,
        },
        // "none" is how a rule looks that was removed.
        role: read_role(&rule["role"])?,
    })
}

/// Applies a Google `calendarList` entry to a local calendar while preserving fields with
/// pending local edits in `unsent`.
fn update(calendar: &mut Calendar, entry: &Value, unsent: &[&Op]) {
    let (mut keep_name, mut keep_color, mut keep_visible, mut keep_reminders) =
        (false, false, false, false);
    for op in unsent {
        if let Op::Calendar {
            name,
            color,
            visible,
            reminders,
        } = op
        {
            keep_name |= name.is_some();
            keep_color |= color.is_some();
            keep_visible |= visible.is_some();
            keep_reminders |= reminders.is_some();
        }
    }
    let own_name = event::text(&entry["summaryOverride"]);
    let hidden = entry["hidden"] == true;
    let reminders = match &entry["defaultReminders"] {
        Value::Array(list) => json!(list),
        _ => json!([]),
    };
    if !keep_name {
        calendar.name = own_name
            .clone()
            .or_else(|| event::text(&entry["summary"]))
            .unwrap_or_else(|| "Untitled".to_string());
    }
    if !keep_color && let Some(color) = event::text(&entry["backgroundColor"]) {
        calendar.color = color.to_ascii_uppercase();
    }
    if !keep_visible {
        calendar.visible = entry["selected"] == true && !hidden;
    }
    let meetings = &entry["conferenceProperties"]["allowedConferenceSolutionTypes"];
    let meetings = meetings.as_array().into_iter().flatten();
    let old = calendar.google.take();
    let known = old.as_ref().map(|old| old.reminders.clone());
    let reminders = if keep_reminders {
        known.clone().unwrap_or(reminders)
    } else {
        reminders
    };
    // Only when they changed on Google, or defaults that were cleared in Daze would return.
    if known.as_ref() != Some(&reminders)
        && let Some(defaults) = &mut calendar.default_alerts
    {
        let known = known.unwrap_or(Value::Null);
        defaults.timed = merge_alerts(&defaults.timed, &known, &reminders, false);
    }
    calendar.google = Some(GoogleState {
        role: read_role(&entry["accessRole"]).unwrap_or(AccessRole::FreeBusy),
        primary: entry["primary"] == true,
        hidden: hidden && !keep_visible,
        meet: meetings.into_iter().any(|kind| kind == "hangoutsMeet"),
        renamed: own_name.is_some(),
        time_zone: event::text(&entry["timeZone"]),
        reminders,
        synced_at: old.as_ref().and_then(|old| old.synced_at),
        last_error: old.as_ref().and_then(|old| old.last_error.clone()),
        removing: old.is_some_and(|old| old.removing),
    });
    calendar.capabilities = capabilities(calendar);
}

impl GoogleProvider {
    /// Reads the calendar list. Returns whether anything changed. The caller holds the
    /// account's turn.
    pub(super) async fn sync_list(&self, account: &Account) -> Result<bool> {
        let result = self.read_list(account).await;
        let problem = result
            .as_ref()
            .err()
            .map(|error| error.sentence().to_string());
        self.store
            .update_account(&account.id, |account| account.last_error = problem)?;
        Ok(result?)
    }

    async fn read_list(&self, account: &Account) -> ApiResult<bool> {
        let now = (self.clock)();
        let is_old = account
            .listed_fully_at
            .is_none_or(|last| last > now || last.duration_until(now) >= FULL_LIST_EVERY);
        let token = account.list_token.as_deref().filter(|_| !is_old);
        let (entries, next, full) = match self.read_entries(&account.id, token).await {
            Ok((entries, next)) => (entries, next, token.is_none()),
            Err(ApiError::FullSyncRequired) => {
                let (entries, next) = self.read_entries(&account.id, None).await?;
                (entries, next, true)
            }
            Err(error) => return Err(error),
        };
        if full {
            // Events are read after this, and need it for their colors.
            let colors = self
                .call(&account.id, Method::GET, &["colors"], &[], None, None)
                .await?;
            let palette: Palette = colors["event"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(id, color)| {
                    let color = color["background"].as_str()?;
                    Some((id.clone(), color.to_ascii_uppercase()))
                })
                .collect();
            if !palette.is_empty() {
                self.store.set_setting(PALETTE, &palette)?;
            }
        }
        Ok(block_in_place(|| {
            self.take_in_list(&account.id, &entries, next, full, now)
        })?)
    }

    async fn read_entries(
        &self,
        account: &AccountId,
        token: Option<&str>,
    ) -> ApiResult<(Vec<Value>, Option<String>)> {
        let mut entries = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut query = vec![("maxResults", "250"), ("showHidden", "true")];
            query.extend(token.map(|token| ("syncToken", token)));
            query.extend(page.as_deref().map(|page| ("pageToken", page)));
            let path = ["users", "me", "calendarList"];
            let mut answer = self
                .call(account, Method::GET, &path, &query, None, None)
                .await?;
            if let Value::Array(items) = answer["items"].take() {
                entries.extend(items);
            }
            page = event::text(&answer["nextPageToken"]);
            if page.is_none() {
                return Ok((entries, event::text(&answer["nextSyncToken"])));
            }
        }
    }

    fn take_in_list(
        &self,
        account: &AccountId,
        entries: &[Value],
        token: Option<String>,
        full: bool,
        now: Timestamp,
    ) -> Result<bool> {
        let _editing = lock(&self.editing);
        let before = self.store.change_count()?;
        let mut listed = Vec::new();
        for entry in entries {
            let Some(remote_id) = entry["id"].as_str() else {
                continue;
            };
            let id = CalendarId::for_provider(account, remote_id);
            if entry["deleted"] == true {
                self.store.delete_calendar(&id)?;
                continue;
            }
            listed.push(id);
            self.store_entry(account, remote_id, entry)?;
        }
        if full {
            for calendar in self.calendars_of(account)? {
                if !listed.contains(&calendar.id) {
                    self.store.delete_calendar(&calendar.id)?;
                }
            }
        }
        let changed = self.store.change_count()? != before;
        self.store.update_account(account, |account| {
            account.list_token = token;
            account.listed_at = Some(now);
            if full {
                account.listed_fully_at = Some(now);
            }
        })?;
        Ok(changed)
    }

    fn store_entry(&self, account: &AccountId, remote_id: &str, entry: &Value) -> Result<Calendar> {
        let id = CalendarId::for_provider(account, remote_id);
        let queue = Queue::load(self)?;
        let unsent: Vec<&Op> = queue
            .entries
            .iter()
            .filter(|one| one.row.calendar_id == id && one.edit.is_calendar())
            .map(|one| &one.edit.op)
            .collect();
        if self.store.calendar(&id)?.is_some() {
            return self
                .store
                .update_calendar(&id, |calendar| update(calendar, entry, &unsent));
        }
        let last = self.store.calendars()?.pop();
        let mut calendar = Calendar {
            id,
            source: SourceKind::Google,
            account_id: Some(account.clone()),
            remote_id: Some(remote_id.to_string()),
            name: String::new(),
            color: FALLBACK_COLOR.to_string(),
            visible: true,
            sort_order: last.map_or(0, |last| last.sort_order.saturating_add(1)),
            // Google has defaults for timed events only. For all-day ones the app's own go on.
            default_alerts: Some(AlertDefaults {
                timed: Vec::new(),
                all_day: self.store.alert_defaults()?.all_day,
            }),
            muted: false,
            link: None,
            google: None,
            capabilities: Capabilities::for_source(SourceKind::Google),
        };
        update(&mut calendar, entry, &unsent);
        self.store.upsert_calendar(&calendar)?;
        Ok(calendar)
    }

    fn remote_of(&self, calendar: &Calendar) -> Result<(AccountId, String)> {
        calendar
            .account_id
            .clone()
            .zip(calendar.remote_id.clone())
            .ok_or_else(|| Error::InvalidData("this isn't a Google calendar".to_string()))
    }

    /// Creates a calendar on Google. This needs a connection: Google chooses the ID, so an
    /// attempt whose answer was lost couldn't be told from one that never arrived.
    pub async fn create_calendar(
        &self,
        account: &AccountId,
        name: &str,
        color: &str,
        time_zone: &str,
    ) -> Result<Calendar> {
        if self.store.account(account)?.is_none() {
            return Err(Error::NotFound(format!("account {account}")));
        }
        let turn = self.turn(account);
        let _turn = turn.lock().await;
        let body = json!({ "summary": name, "timeZone": time_zone });
        let made = self
            .call(
                account,
                Method::POST,
                &["calendars"],
                &[],
                None,
                Some(&body),
            )
            .await?;
        let remote_id = event::text(&made["id"]).ok_or(ApiError::Unexpected)?;
        let path = ["users", "me", "calendarList", &remote_id];
        let look = json!({
            "backgroundColor": color,
            "foregroundColor": readable_on(color),
            "selected": true,
        });
        let query = [("colorRgbFormat", "true")];
        let entry = self
            .call(account, Method::PATCH, &path, &query, None, Some(&look))
            .await;
        let entry = match entry {
            Ok(entry) => entry,
            // The calendar exists, so it is shown. The next look at the list corrects it.
            Err(_) => json!({
                "summary": name,
                "backgroundColor": color,
                "accessRole": "owner",
                "selected": true,
                "timeZone": time_zone,
            }),
        };
        block_in_place(|| {
            let _editing = lock(&self.editing);
            self.store_entry(account, &remote_id, &entry)
        })
    }

    // ----- Sharing ---------------------------------------------------------------------------

    pub async fn sharing(&self, calendar: &Calendar) -> Result<Vec<SharingRule>> {
        let (account, id) = self.remote_of(calendar)?;
        let path = ["calendars", id.as_str(), "acl"];
        let mut rules = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut query = vec![("maxResults", "250")];
            query.extend(page.as_deref().map(|page| ("pageToken", page)));
            let answer = self
                .call(&account, Method::GET, &path, &query, None, None)
                .await?;
            let items = answer["items"].as_array().into_iter().flatten();
            rules.extend(items.filter_map(read_rule));
            page = event::text(&answer["nextPageToken"]);
            if page.is_none() {
                return Ok(rules);
            }
        }
    }

    /// Shares a calendar. When `notify` is true, Google emails the recipient.
    pub async fn share(
        &self,
        calendar: &Calendar,
        grantee: &Grantee,
        role: AccessRole,
        notify: bool,
    ) -> Result<SharingRule> {
        let (account, id) = self.remote_of(calendar)?;
        let scope = match grantee {
            Grantee::Everyone => json!({ "type": "default" }),
            Grantee::User(value) => json!({ "type": "user", "value": value }),
            Grantee::Group(value) => json!({ "type": "group", "value": value }),
            Grantee::Domain(value) => json!({ "type": "domain", "value": value }),
        };
        let body = json!({ "role": write_role(role), "scope": scope });
        let path = ["calendars", id.as_str(), "acl"];
        let query = [("sendNotifications", if notify { "true" } else { "false" })];
        let rule = self
            .call(&account, Method::POST, &path, &query, None, Some(&body))
            .await?;
        read_rule(&rule).ok_or_else(|| ApiError::Unexpected.into())
    }

    pub async fn change_sharing(
        &self,
        calendar: &Calendar,
        rule: &str,
        role: AccessRole,
        notify: bool,
    ) -> Result<SharingRule> {
        let (account, id) = self.remote_of(calendar)?;
        let path = ["calendars", id.as_str(), "acl", rule];
        let query = [("sendNotifications", if notify { "true" } else { "false" })];
        let body = json!({ "role": write_role(role) });
        let rule = self
            .call(&account, Method::PATCH, &path, &query, None, Some(&body))
            .await?;
        read_rule(&rule).ok_or_else(|| ApiError::Unexpected.into())
    }

    pub async fn stop_sharing(&self, calendar: &Calendar, rule: &str) -> Result<()> {
        let (account, id) = self.remote_of(calendar)?;
        let path = ["calendars", id.as_str(), "acl", rule];
        let removed = self
            .call(&account, Method::DELETE, &path, &[], None, None)
            .await;
        match removed {
            Ok(_) | Err(ApiError::Missing) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}
