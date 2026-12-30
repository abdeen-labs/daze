//! Identifier newtypes, so a calendar ID can't be passed where an event ID belongs.

use serde::{Deserialize, Serialize};

use super::time::OccurrenceKey;

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// A fresh random ID (UUID v4).
            pub fn generate() -> Self {
                Self(uuid::Uuid::new_v4().to_string())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_string())
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

id_type!(
    /// A calendar on this device.
    CalendarId
);
id_type!(
    /// One stored event row: a single event, a series, or an override of one occurrence.
    EventId
);
/// The namespace of [`EventId::for_provider`]. Changing it would give every synced event a new
/// ID on the next sync.
const PROVIDER_NAMESPACE: uuid::Uuid =
    uuid::Uuid::from_u128(0xb7c4_1e0a_58d3_4f6e_8a91_2c6d_f053_7e14);

impl EventId {
    /// The row ID for an event that a provider names `provider_id`: the same every time, and
    /// different in every calendar. A provider's ID must never be used as a row ID directly,
    /// because the same event can be in two calendars, and because whoever writes the
    /// provider's data could then pick the ID of another calendar's event.
    pub fn for_provider(calendar_id: &CalendarId, provider_id: &str) -> Self {
        // The length keeps different pairs from running together into the same name.
        let name = format!("{}:{calendar_id}{provider_id}", calendar_id.0.len());
        Self(uuid::Uuid::new_v5(&PROVIDER_NAMESPACE, name.as_bytes()).to_string())
    }

    /// The row ID for the override of one occurrence. The same on every device, so that two
    /// that change the same occurrence of a synced series at once change the same row.
    pub fn for_override(series: &EventId, key: &OccurrenceKey) -> Self {
        let name = format!("override:{}:{series}{key}", series.0.len());
        Self(uuid::Uuid::new_v5(&PROVIDER_NAMESPACE, name.as_bytes()).to_string())
    }
}

impl CalendarId {
    /// The ID of a calendar that an account's provider names `provider_id`: the same on every
    /// device, and different for the same shared calendar in two accounts.
    pub fn for_provider(account_id: &AccountId, provider_id: &str) -> Self {
        let name = format!("calendar:{}:{account_id}{provider_id}", account_id.0.len());
        Self(uuid::Uuid::new_v5(&PROVIDER_NAMESPACE, name.as_bytes()).to_string())
    }
}

impl AccountId {
    /// The ID of the account that a source knows as `provider_id`. Signing in to it again, on
    /// this device or another, gives the same one.
    pub fn for_provider(source: &str, provider_id: &str) -> Self {
        let name = format!("account:{}:{source}{provider_id}", source.len());
        Self(uuid::Uuid::new_v5(&PROVIDER_NAMESPACE, name.as_bytes()).to_string())
    }
}

id_type!(
    /// A conditional alert rule.
    RuleId
);
id_type!(
    /// A mirroring rule.
    MirroringRuleId
);
id_type!(
    /// A connected account, such as one Google login.
    AccountId
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_event_id_is_stable_and_belongs_to_one_calendar() {
        let id = |calendar: &str, event: &str| EventId::for_provider(&calendar.into(), event);
        assert_eq!(id("work", "abc"), id("work", "abc"));
        assert_ne!(id("work", "abc"), id("home", "abc"));
        assert_ne!(id("work", "abc"), id("work", "abd"));
        assert_ne!(id("work", "abc"), id("worka", "bc"));
    }
}
