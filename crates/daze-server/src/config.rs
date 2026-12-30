//! Settings, all from environment variables. `.env.example` documents them.

use std::net::SocketAddr;

use axum::http::HeaderName;

use crate::apns::ApnsConfig;
use crate::limits::RateLimits;

/// What the router and the sender need to know.
#[derive(Debug, Clone)]
pub struct Config {
    /// The public host name devices sign their requests for: lowercase, with `:port` only if
    /// it isn't 443. Never taken from a request.
    pub public_host: String,
    /// Whether creating an account takes an invite code.
    pub invites_required: bool,
    /// The header in which a proxy in front passes on the client's address, as its last value.
    /// Only set it if there is such a proxy on every way to the server: a client could write
    /// anything into it otherwise.
    pub client_address_header: Option<HeaderName>,
    pub rate_limits: RateLimits,
}

impl Config {
    pub fn new(public_host: impl Into<String>) -> Self {
        Self {
            public_host: public_host.into(),
            invites_required: true,
            client_address_header: None,
            rate_limits: RateLimits::default(),
        }
    }
}

/// What the binary needs besides.
pub struct Environment {
    pub database_url: String,
    pub listen: SocketAddr,
    pub app: Config,
    /// `None` if pushes were turned off on purpose.
    pub apns: Option<ApnsConfig>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{0} is not set")]
    Missing(&'static str),
    /// Names the variable only: its value may be a secret.
    #[error("{0} is not valid: {1}")]
    Invalid(&'static str, &'static str),
}

type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

fn required(get: Lookup, name: &'static str) -> Result<String, ConfigError> {
    get(name).ok_or(ConfigError::Missing(name))
}

fn switch(get: Lookup, name: &'static str, default: bool) -> Result<bool, ConfigError> {
    match get(name).as_deref() {
        None => Ok(default),
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        Some(_) => Err(ConfigError::Invalid(name, "must be `on` or `off`")),
    }
}

/// The database's address alone, for the admin commands.
pub fn database_url() -> Result<String, ConfigError> {
    required(&variable, "DATABASE_URL")
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

impl Environment {
    pub fn read() -> Result<Self, ConfigError> {
        Self::from_lookup(&variable)
    }

    fn from_lookup(get: Lookup) -> Result<Self, ConfigError> {
        let public_host = required(get, "PUBLIC_HOST")?;
        let host_is_plain = public_host
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'-' | b':'));
        if !host_is_plain || public_host.ends_with(":443") {
            return Err(ConfigError::Invalid(
                "PUBLIC_HOST",
                "must be a lowercase host name, without a scheme, path or `:443`",
            ));
        }
        let port = get("PORT").map_or(Ok(8080), |port| {
            port.parse::<u16>()
                .map_err(|_| ConfigError::Invalid("PORT", "must be a port number"))
        })?;
        let client_address_header = get("CLIENT_ADDRESS_HEADER")
            .map(|name| {
                name.parse().map_err(|_| {
                    ConfigError::Invalid("CLIENT_ADDRESS_HEADER", "must be a header name")
                })
            })
            .transpose()?;
        // Off only when asked: a server that starts without its key and quietly sends no
        // alerts is worse than one that doesn't start.
        let apns = if switch(get, "PUSH", true)? {
            Some(ApnsConfig {
                // Some places that hold variables can't hold line breaks.
                key_pem: required(get, "APNS_KEY")?.replace("\\n", "\n"),
                key_id: required(get, "APNS_KEY_ID")?,
                team_id: required(get, "APNS_TEAM_ID")?,
                topic: get("APNS_TOPIC").unwrap_or_else(|| "dev.abdeen.calendar".into()),
            })
        } else {
            None
        };
        Ok(Self {
            database_url: required(get, "DATABASE_URL")?,
            // Both families: Railway's private network is IPv6.
            listen: SocketAddr::new(std::net::Ipv6Addr::UNSPECIFIED.into(), port),
            app: Config {
                public_host,
                invites_required: switch(get, "INVITES_REQUIRED", true)?,
                client_address_header,
                rate_limits: RateLimits::default(),
            },
            apns,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(variables: &[(&str, &str)]) -> Result<Environment, String> {
        Environment::from_lookup(&|name| {
            let found = variables.iter().rev().find(|(key, _)| *key == name);
            found.map(|(_, value)| (*value).to_owned())
        })
        .map_err(|error| error.to_string())
    }

    const BASE: [(&str, &str); 3] = [
        ("DATABASE_URL", "postgres://localhost/daze"),
        ("PUBLIC_HOST", "alerts.example.com"),
        ("PUSH", "off"),
    ];

    #[test]
    fn a_mistyped_switch_stops_the_server_from_starting() {
        let off = [&BASE[..], &[("INVITES_REQUIRED", "off")]].concat();
        assert!(!read(&off).unwrap().app.invites_required);
        let typo = [&BASE[..], &[("INVITES_REQUIRED", "fales")]].concat();
        assert!(read(&typo).is_err());
    }

    #[test]
    fn a_missing_push_key_stops_the_server_from_starting() {
        assert_eq!(
            read(&BASE[..2]).err().unwrap(),
            ConfigError::Missing("APNS_KEY").to_string()
        );
    }

    #[test]
    fn the_public_host_must_be_what_devices_sign() {
        for host in [
            "https://a.example",
            "A.example",
            "a.example/",
            "a.example:443",
        ] {
            assert!(read(&[&BASE[..], &[("PUBLIC_HOST", host)]].concat()).is_err());
        }
        assert!(read(&[&BASE[..], &[("PUBLIC_HOST", "localhost:8080")]].concat()).is_ok());
    }
}
