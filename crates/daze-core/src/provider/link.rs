use std::sync::{Arc, LazyLock};

use jiff::{SignedDuration, Timestamp};
use reqwest::{Client, Url};
use tokio::task::block_in_place;

use super::{
    BoxFuture, CalendarProvider, EditScope, Located, Refreshed, SaveRequest, WriteContext,
};
use crate::error::{Error, Result};
use crate::ics::{self, ParsedFeed};
use crate::link::{self, FetchOutcome, failure};
use crate::model::{Calendar, CalendarId, Capabilities, Event, EventId, LinkState, SourceKind};
use crate::platform::{SecretStore, link_url_key};
use crate::store::Store;

const REFRESH_EVERY: SignedDuration = SignedDuration::from_hours(1);

/// Gets a feed. Separate from [`link::fetch`] so that tests never use the network.
pub trait FeedFetcher: Send + Sync {
    /// As [`link::fetch`]. Errors must not contain any part of the address.
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        etag: Option<&'a str>,
        last_modified: Option<&'a str>,
    ) -> BoxFuture<'a, Result<FetchOutcome>>;
}

/// Fetches over HTTPS.
pub struct HttpFetcher {
    /// Built on first use, so that a problem with it can't keep the app from opening.
    client: LazyLock<Result<Client>>,
}

impl HttpFetcher {
    pub fn new() -> Self {
        Self {
            client: LazyLock::new(link::http_client),
        }
    }
}

impl Default for HttpFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl FeedFetcher for HttpFetcher {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        etag: Option<&'a str>,
        last_modified: Option<&'a str>,
    ) -> BoxFuture<'a, Result<FetchOutcome>> {
        Box::pin(async move {
            let client = self.client.as_ref().map_err(Clone::clone)?;
            link::fetch(client, url, etag, last_modified).await
        })
    }
}

/// A checked request to follow a feed. It holds the address, so it has no `Debug`.
pub struct LinkSubscription {
    url: String,
    host: String,
    name: Option<String>,
    color: String,
}

impl LinkSubscription {
    /// Checks everything that can be checked without the network. A blank `name` counts as
    /// none, and the feed's own name is used.
    pub fn new(url: &str, name: Option<&str>, color: &str) -> Result<Self> {
        let url = link::normalize_url(url)?;
        let host = Url::parse(&url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_string))
            .ok_or_else(|| Error::InvalidData("this isn't a calendar link".to_string()))?;
        crate::engine::check_color(color)?;
        let name = name.map(str::trim).filter(|name| !name.is_empty());
        Ok(Self {
            url,
            host,
            name: name.map(str::to_string),
            color: color.to_string(),
        })
    }
}

/// Read-only calendars that follow an ICS feed.
///
/// The feed's address can hold a private token. It is kept in the secret store, and the
/// database, errors and logs only ever get what [`LinkState::redact`] leaves of it.
pub struct LinkProvider {
    store: Arc<Store>,
    secrets: Arc<dyn SecretStore>,
    fetcher: Arc<dyn FeedFetcher>,
}

impl LinkProvider {
    pub fn new(
        store: Arc<Store>,
        secrets: Arc<dyn SecretStore>,
        fetcher: Arc<dyn FeedFetcher>,
    ) -> Self {
        Self {
            store,
            secrets,
            fetcher,
        }
    }

    /// Fetches the feed and, only if that works, creates a calendar for it. On failure
    /// nothing is kept.
    pub async fn subscribe(
        &self,
        request: &LinkSubscription,
        sort_order: i64,
        now: Timestamp,
    ) -> Result<Calendar> {
        let id = CalendarId::generate();
        let fetched = self
            .fetcher
            .fetch(&request.url, None, None)
            .await
            .map_err(plain)?;
        let FetchOutcome::Fetched {
            body,
            etag,
            last_modified,
        } = fetched
        else {
            return Err(Error::Network(failure::UNEXPECTED.to_string()));
        };
        block_in_place(|| {
            let feed = parse(&body, &id)?;
            let calendar = Calendar {
                id: id.clone(),
                source: SourceKind::Link,
                account_id: None,
                remote_id: None,
                name: request
                    .name
                    .clone()
                    .or_else(|| feed.name.clone())
                    .unwrap_or_else(|| request.host.clone()),
                color: request.color.clone(),
                visible: true,
                sort_order,
                default_alerts: None,
                link: Some(LinkState {
                    display_url: LinkState::redact(&request.url),
                    etag: None,
                    last_modified: None,
                    last_fetched_at: None,
                    last_error: None,
                }),
                google: None,
                capabilities: Capabilities::for_source(SourceKind::Link),
            };
            let key = link_url_key(&id);
            self.secrets.set(&key, request.url.as_bytes())?;
            // The calendar counts as never fetched until its events are in, so a crash in
            // between is repaired by the next refresh.
            let stored = self
                .store
                .upsert_calendar(&calendar)
                .and_then(|()| self.store.replace_calendar_events(&id, &feed.events))
                .and_then(|()| self.record_success(&id, &feed, etag, last_modified, now));
            if stored.is_err() {
                let _ = self.store.delete_calendar(&id);
                let _ = self.secrets.delete(&key);
            }
            stored
        })
    }

    pub(crate) fn address(&self, id: &CalendarId) -> Result<String> {
        self.secrets
            .get(&link_url_key(id))?
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .ok_or_else(|| Error::InvalidData(failure::LINK_UNKNOWN.to_string()))
    }

    async fn update(&self, calendar: &Calendar, now: Timestamp) -> Result<Refreshed> {
        let id = &calendar.id;
        let url = block_in_place(|| self.address(id))?;
        let state = calendar.link.as_ref();
        let outcome = self
            .fetcher
            .fetch(
                &url,
                state.and_then(|link| link.etag.as_deref()),
                state.and_then(|link| link.last_modified.as_deref()),
            )
            .await
            .map_err(plain)?;
        let FetchOutcome::Fetched {
            body,
            etag,
            last_modified,
        } = outcome
        else {
            self.store.update_calendar(id, |calendar| {
                if let Some(link) = &mut calendar.link {
                    link.last_fetched_at = Some(now);
                    link.last_error = None;
                }
            })?;
            return Ok(Refreshed {
                calendar: true,
                ..Refreshed::default()
            });
        };
        block_in_place(|| {
            let feed = parse(&body, id)?;
            let moved = self.moved(&feed.events)?;
            let before = self.store.change_count()?;
            if feed.truncated {
                // What is missing may only have been cut off, so it stays.
                self.store.upsert_events(&feed.events)?;
            } else {
                self.store.replace_calendar_events(id, &feed.events)?;
            }
            let events = self.store.change_count()? != before;
            // Last, so that a crash before it leads to another full fetch, not to a "not
            // modified" for events that were never stored.
            self.record_success(id, &feed, etag, last_modified, now)?;
            Ok(Refreshed {
                calendar: true,
                events,
                moved,
            })
        })
    }

    fn record_success(
        &self,
        id: &CalendarId,
        feed: &ParsedFeed,
        etag: Option<String>,
        last_modified: Option<String>,
        now: Timestamp,
    ) -> Result<Calendar> {
        self.store.update_calendar(id, |calendar| {
            if let Some(link) = &mut calendar.link {
                // With validators, the next answer to a truncated feed could be "not
                // modified", and the missing part would never arrive.
                link.etag = etag.filter(|_| !feed.truncated);
                link.last_modified = last_modified.filter(|_| !feed.truncated);
                link.last_fetched_at = Some(now);
                link.last_error = None;
            }
        })
    }

    fn moved(&self, incoming: &[Event]) -> Result<Vec<EventId>> {
        let mut moved = Vec::new();
        for row in incoming.iter().filter(|row| row.is_override()) {
            // A damaged row is about to be replaced, so it is no reason to stop.
            let stored = self.store.event(&row.id).unwrap_or(None);
            if stored.is_some_and(|stored| stored.time != row.time) {
                moved.push(row.id.clone());
            }
        }
        Ok(moved)
    }
}

impl CalendarProvider for LinkProvider {
    fn source(&self) -> SourceKind {
        SourceKind::Link
    }

    fn save(&self, request: &SaveRequest<'_>) -> Result<EventId> {
        Err(read_only(request.calendar))
    }

    fn delete(
        &self,
        calendar: &Calendar,
        _target: &Located,
        _scope: EditScope,
        _context: &WriteContext<'_>,
    ) -> Result<()> {
        Err(read_only(calendar))
    }

    fn remove_calendar(&self, calendar: &Calendar) -> Result<()> {
        let key = link_url_key(&calendar.id);
        // The secret goes first: if that fails, the user still has a calendar to remove, and
        // a private address is never left behind with nothing pointing at it.
        let address = self.secrets.get(&key)?;
        self.secrets.delete(&key)?;
        if let Err(error) = self.store.delete_calendar(&calendar.id) {
            if let Some(address) = address {
                self.secrets.set(&key, &address)?;
            }
            return Err(error);
        }
        Ok(())
    }

    fn is_due(&self, calendar: &Calendar, now: Timestamp) -> bool {
        let last = calendar.link.as_ref().and_then(|link| link.last_fetched_at);
        // A time in the future means the device's clock was wrong, then or now.
        last.is_none_or(|last| last > now || last.duration_until(now) >= REFRESH_EVERY)
    }

    fn refresh<'a>(
        &'a self,
        calendar: &'a Calendar,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Refreshed>> {
        Box::pin(async move {
            let result = self.update(calendar, now).await;
            if let Err(error) = &result {
                let message = reason(error);
                // The calendar can be gone by now, which is not a new problem.
                let _ = self.store.update_calendar(&calendar.id, |calendar| {
                    if let Some(link) = &mut calendar.link {
                        link.last_error = Some(message);
                    }
                });
            }
            result
        })
    }
}

fn read_only(calendar: &Calendar) -> Error {
    Error::ReadOnly(format!(
        "calendar {} follows a link, and only its publisher can change its events",
        calendar.id
    ))
}

fn parse(body: &str, id: &CalendarId) -> Result<ParsedFeed> {
    let feed = ics::parse_feed(body, id).map_err(plain)?;
    if !feed.warnings.is_empty() || feed.truncated {
        // The warnings themselves quote event titles.
        log::warn!(
            "calendar {id}: {} problems in its feed{}",
            feed.warnings.len(),
            if feed.truncated {
                ", which was also cut short"
            } else {
                ""
            }
        );
    }
    Ok(feed)
}

/// An error whose message may be shown, whatever the fetcher or parser said. Anything that
/// isn't one of the fixed sentences could repeat the feed's address.
fn plain(error: Error) -> Error {
    match error {
        Error::Network(message) if !failure::ALL.contains(&message.as_str()) => {
            Error::Network(failure::NOT_LOADED.to_string())
        }
        Error::InvalidData(message) if !failure::ALL.contains(&message.as_str()) => {
            Error::InvalidData(failure::NOT_A_CALENDAR.to_string())
        }
        other => other,
    }
}

/// What to show next to a calendar whose refresh failed: one of the fixed sentences.
fn reason(error: &Error) -> String {
    match plain(error.clone()) {
        Error::Network(message) | Error::InvalidData(message) => message,
        // The secret store's failures.
        Error::Other(_) => failure::LINK_UNREADABLE.to_string(),
        _ => failure::NOT_SAVED.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fixed_sentences_are_ever_shown() {
        let leak = "no route to https://example.com/private-s3cret/basic.ics".to_string();
        for (error, shown) in [
            (
                Error::Network(leak.clone()),
                "The calendar couldn't be loaded.",
            ),
            (
                Error::InvalidData(leak.clone()),
                "This link didn't return a calendar.",
            ),
            (
                Error::Database(leak.clone()),
                "The calendar loaded, but its events couldn't be saved.",
            ),
            (
                Error::Other(leak),
                "The calendar's link couldn't be read from the Keychain.",
            ),
            (
                Error::Network(failure::TIMED_OUT.to_string()),
                "The calendar's server took too long to answer.",
            ),
        ] {
            assert_eq!(reason(&error), shown);
        }
    }
}
