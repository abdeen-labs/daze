//! Link calendars: fetching an ICS feed over HTTPS.
//!
//! Feed addresses are often secrets in themselves (Google's "secret address", for example),
//! so no error message here includes one, and no `Referer` is sent.

use std::error::Error as _;
use std::time::Duration;

use reqwest::header::{ACCEPT, ETAG, HeaderMap, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED};
use reqwest::{Client, ClientBuilder, StatusCode, Url, redirect};

use crate::error::{Error, Result};
use crate::ics::decode_text;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Covers the whole request, including reading the body.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_REDIRECTS: usize = 5;
/// The largest feed accepted, after decompression.
pub const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
const MAX_URL_BYTES: usize = 8 * 1024;
/// A longer validator isn't worth storing; the next fetch is simply unconditional.
const MAX_VALIDATOR_BYTES: usize = 1024;

/// Everything that is ever said about a feed that couldn't be loaded. The app shows these to
/// the user as they are, and because they are fixed, none can repeat an address or a
/// library's own wording.
pub mod failure {
    pub const UNREACHABLE: &str = "The calendar's server couldn't be reached.";
    pub const INSECURE: &str = "A secure connection to the calendar's server couldn't be made.";
    pub const TIMED_OUT: &str = "The calendar's server took too long to answer.";
    pub const INTERRUPTED: &str = "The connection was lost while the calendar was loading.";
    pub const REDIRECTED: &str =
        "The calendar's link redirects too many times or to an address that isn't secure.";
    pub const REFUSED: &str =
        "The server refused access to this calendar; check that it is still shared.";
    pub const MISSING: &str =
        "There is no calendar at this link anymore; it may have moved or been deleted.";
    pub const BUSY: &str = "The calendar's server is getting too many requests; try again later.";
    pub const SERVER_PROBLEM: &str = "The calendar's server is having problems; try again later.";
    pub const UNEXPECTED: &str = "The calendar's server gave an unexpected answer.";
    pub const TOO_LARGE: &str = "This calendar is too large to load.";
    pub const NOT_A_CALENDAR: &str = "This link didn't return a calendar.";
    pub const NOT_LOADED: &str = "The calendar couldn't be loaded.";
    pub const LINK_UNKNOWN: &str =
        "This device no longer has the calendar's link; remove the calendar and add it again.";
    pub const LINK_UNREADABLE: &str = "The calendar's link couldn't be read from the Keychain.";
    pub const NOT_SAVED: &str = "The calendar loaded, but its events couldn't be saved.";

    pub const ALL: [&str; 16] = [
        UNREACHABLE,
        INSECURE,
        TIMED_OUT,
        INTERRUPTED,
        REDIRECTED,
        REFUSED,
        MISSING,
        BUSY,
        SERVER_PROBLEM,
        UNEXPECTED,
        TOO_LARGE,
        NOT_A_CALENDAR,
        NOT_LOADED,
        LINK_UNKNOWN,
        LINK_UNREADABLE,
        NOT_SAVED,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchOutcome {
    /// The feed is the same as last time.
    NotModified,
    Fetched {
        body: String,
        /// Pass these to the next [`fetch`].
        etag: Option<String>,
        last_modified: Option<String>,
    },
}

/// Turns what the user typed or clicked into the address to fetch, which is always HTTPS.
///
/// `webcal://` and `webcals://` are ways of writing a feed address, and become `https://`.
/// Plain `http://` is upgraded too: nearly every host serves the same feed over HTTPS, and
/// one that doesn't fails to connect rather than being read in the clear.
///
/// An address with a user name or password in it is refused, because link addresses are
/// kept in the database and passwords must not be.
pub fn normalize_url(input: &str) -> Result<String> {
    let invalid = |message: &str| Error::InvalidData(message.to_string());
    let input = input.trim();
    if input.len() > MAX_URL_BYTES {
        return Err(invalid("this calendar link is too long"));
    }
    let not_a_link = "this isn't a calendar link; it should start with https:// or webcal://";
    let (scheme, rest) = input.split_once("://").ok_or_else(|| invalid(not_a_link))?;
    let scheme = match scheme.to_ascii_lowercase().as_str() {
        // Parsed as http so that an explicit port 80 is recognized as the default and
        // dropped, instead of surviving into the HTTPS address.
        "http" | "webcal" => "http",
        "https" | "webcals" => "https",
        _ => return Err(invalid(not_a_link)),
    };
    let mut url = Url::parse(&format!("{scheme}://{rest}")).map_err(|_| invalid(not_a_link))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid(
            "calendar links that contain a user name or password aren't supported",
        ));
    }
    url.set_scheme("https").map_err(|()| invalid(not_a_link))?;
    url.set_fragment(None);
    Ok(url.into())
}

/// The client to pass to [`fetch`]. It refuses anything but HTTPS, redirects included.
pub fn http_client() -> Result<Client> {
    // rustls 0.24 stops choosing a provider by itself. This one is process-wide and can be
    // set only once, so losing the race to another caller is fine.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    build(client_builder().https_only(true))
}

fn client_builder() -> ClientBuilder {
    Client::builder()
        .user_agent(concat!("Daze/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TOTAL_TIMEOUT)
        .redirect(redirect::Policy::limited(MAX_REDIRECTS))
        .referer(false)
        .gzip(true)
}

fn build(builder: ClientBuilder) -> Result<Client> {
    builder
        .build()
        .map_err(|_| Error::Network(failure::INSECURE.to_string()))
}

/// Fetches a feed, or learns that it hasn't changed since the fetch that returned these
/// validators. `url` must be HTTPS; see [`normalize_url`].
pub async fn fetch(
    client: &Client,
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> Result<FetchOutcome> {
    let url = Url::parse(url)
        .map_err(|_| Error::InvalidData("this isn't a calendar link".to_string()))?;
    if url.scheme() != "https" {
        return Err(Error::InvalidData(
            "calendar links are only fetched over HTTPS".to_string(),
        ));
    }
    fetch_any_scheme(client, url, etag, last_modified, MAX_BODY_BYTES).await
}

/// [`fetch`] without the HTTPS check. Private so that only this module's tests can use it
/// to reach a server on `127.0.0.1`.
async fn fetch_any_scheme(
    client: &Client,
    url: Url,
    etag: Option<&str>,
    last_modified: Option<&str>,
    max_bytes: usize,
) -> Result<FetchOutcome> {
    let mut request = client
        .get(url)
        .header(ACCEPT, "text/calendar, text/plain;q=0.9, */*;q=0.5");
    let mut is_conditional = false;
    for (name, value) in [(IF_NONE_MATCH, etag), (IF_MODIFIED_SINCE, last_modified)] {
        // A stored value that can't be a header is as good as none.
        if let Some(value) = value.and_then(|v| reqwest::header::HeaderValue::from_str(v).ok()) {
            request = request.header(name, value);
            is_conditional = true;
        }
    }

    let mut response = request.send().await.map_err(|e| describe(&e))?;
    let status = response.status();
    if status == StatusCode::NOT_MODIFIED && is_conditional {
        return Ok(FetchOutcome::NotModified);
    }
    if !status.is_success() {
        return Err(Error::Network(status_message(status).to_string()));
    }

    let too_large = || Error::Network(failure::TOO_LARGE.to_string());
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes as u64)
    {
        return Err(too_large());
    }
    let etag = validator(response.headers(), ETAG);
    let last_modified = validator(response.headers(), LAST_MODIFIED);
    // Chunks arrive decompressed, so a small response that inflates hugely stops here too.
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| describe(&e))? {
        if body.len() + chunk.len() > max_bytes {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(FetchOutcome::Fetched {
        body: decode_text(&body),
        etag,
        last_modified,
    })
}

fn validator(headers: &HeaderMap, name: reqwest::header::HeaderName) -> Option<String> {
    let value = headers.get(name)?.to_str().ok()?;
    (!value.is_empty() && value.len() <= MAX_VALIDATOR_BYTES).then(|| value.to_string())
}

fn status_message(status: StatusCode) -> &'static str {
    match status.as_u16() {
        401 | 403 => failure::REFUSED,
        404 | 410 => failure::MISSING,
        429 => failure::BUSY,
        500..=599 => failure::SERVER_PROBLEM,
        _ => failure::UNEXPECTED,
    }
}

/// `reqwest` puts the address in its own messages, and the TLS library names the host, so
/// only the kind of error is used.
fn describe(error: &reqwest::Error) -> Error {
    let message = if error.is_timeout() {
        failure::TIMED_OUT
    } else if error.is_redirect() {
        failure::REDIRECTED
    } else if error.is_connect() {
        if is_tls(error) {
            failure::INSECURE
        } else {
            failure::UNREACHABLE
        }
    } else if error.is_body() || error.is_decode() {
        failure::INTERRUPTED
    } else {
        failure::NOT_LOADED
    };
    Error::Network(message.to_string())
}

/// Whether the server was reached and only the encryption failed, which is a different thing
/// for the user to look into.
fn is_tls(error: &reqwest::Error) -> bool {
    let mut cause = error.source();
    while let Some(error) = cause {
        if error.is::<rustls::Error>() {
            return true;
        }
        // An I/O error leaves out the error it wraps when asked for its source.
        cause = match error.downcast_ref::<std::io::Error>() {
            Some(io) => io.get_ref().map(|wrapped| wrapped as _),
            None => error.source(),
        };
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;

    const FEED: &str = "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n";
    /// `FEED`, compressed.
    const GZIPPED_FEED: &[u8] = &[
        0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0x73, 0x72, 0x75, 0xf7, 0xf4,
        0xb3, 0x0a, 0x73, 0x76, 0xf4, 0x71, 0xf5, 0x73, 0x71, 0x0c, 0xe2, 0xe5, 0x02, 0x52, 0xc8,
        0x5c, 0x00, 0xf2, 0xa1, 0x59, 0x98, 0x20, 0x00, 0x00, 0x00,
    ];

    /// Answers one connection per response, in order, and returns the requests it got.
    async fn serve(responses: Vec<Vec<u8>>) -> (Url, JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for response in responses {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut buffer = [0; 1024];
                while !request.ends_with(b"\r\n\r\n") {
                    let count = socket.read(&mut buffer).await.unwrap();
                    assert!(count > 0, "the client hung up");
                    request.extend_from_slice(&buffer[..count]);
                }
                requests.push(String::from_utf8(request).unwrap().to_ascii_lowercase());
                // The client may hang up early, as it does when a body is too large.
                let _ = socket.write_all(&response).await;
                let _ = socket.shutdown().await;
            }
            requests
        });
        (
            Url::parse(&format!("http://{address}/secret-token.ics")).unwrap(),
            server,
        )
    }

    fn response(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn local_client() -> Client {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        build(client_builder().no_proxy()).unwrap()
    }

    async fn get(url: Url) -> Result<FetchOutcome> {
        fetch_any_scheme(&local_client(), url, None, None, MAX_BODY_BYTES).await
    }

    fn body_of(outcome: FetchOutcome) -> String {
        match outcome {
            FetchOutcome::Fetched { body, .. } => body,
            FetchOutcome::NotModified => panic!("expected a body"),
        }
    }

    #[test]
    fn calendar_links_become_https() {
        for (input, expected) in [
            ("webcal://example.com/a.ics", "https://example.com/a.ics"),
            ("WebCal://example.com/a.ics", "https://example.com/a.ics"),
            ("webcals://example.com/a.ics", "https://example.com/a.ics"),
            ("http://example.com:80/a.ics", "https://example.com/a.ics"),
            (
                "  https://example.com:8443/a.ics?token=x%20y#top\n",
                "https://example.com:8443/a.ics?token=x%20y",
            ),
        ] {
            assert_eq!(normalize_url(input).unwrap(), expected, "{input}");
        }
    }

    #[test]
    fn anything_that_is_not_a_web_address_is_rejected() {
        for input in [
            "",
            "example.com/a.ics",
            "my calendar",
            "https://",
            "file:///etc/passwd",
            "ftp://example.com/a.ics",
            "javascript://example.com",
            "https://user:pass@example.com/a.ics",
        ] {
            assert!(normalize_url(input).is_err(), "{input}");
        }
    }

    #[tokio::test]
    async fn a_first_fetch_returns_the_body_and_validators() {
        let headers = "ETag: \"v1\"\r\nLast-Modified: Tue, 29 Dec 2026 10:00:00 GMT\r\n";
        let (url, server) = serve(vec![response("200 OK", headers, FEED.as_bytes())]).await;
        assert_eq!(
            get(url).await.unwrap(),
            FetchOutcome::Fetched {
                body: FEED.to_string(),
                etag: Some("\"v1\"".to_string()),
                last_modified: Some("Tue, 29 Dec 2026 10:00:00 GMT".to_string()),
            }
        );
        let request = &server.await.unwrap()[0];
        let agent = format!("user-agent: daze/{}\r\n", env!("CARGO_PKG_VERSION"));
        assert!(request.contains(&agent), "{request}");
        assert!(request.contains("accept-encoding: gzip"), "{request}");
        assert!(!request.contains("if-none-match"), "{request}");
    }

    #[tokio::test]
    async fn an_unchanged_feed_is_not_downloaded_again() {
        let (url, server) = serve(vec![
            b"HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n".to_vec(),
        ])
        .await;
        let date = "Tue, 29 Dec 2026 10:00:00 GMT";
        let outcome = fetch_any_scheme(
            &local_client(),
            url,
            Some("\"v1\""),
            Some(date),
            MAX_BODY_BYTES,
        )
        .await;
        assert_eq!(outcome.unwrap(), FetchOutcome::NotModified);
        let request = &server.await.unwrap()[0];
        assert!(request.contains("if-none-match: \"v1\"\r\n"), "{request}");
        assert!(
            request.contains(&format!(
                "if-modified-since: {}\r\n",
                date.to_ascii_lowercase()
            )),
            "{request}"
        );
    }

    #[tokio::test]
    async fn a_compressed_feed_is_decompressed() {
        let headers = "Content-Encoding: gzip\r\n";
        let (url, _) = serve(vec![response("200 OK", headers, GZIPPED_FEED)]).await;
        assert_eq!(body_of(get(url).await.unwrap()), FEED);
    }

    #[tokio::test]
    async fn a_byte_order_mark_and_invalid_bytes_are_tolerated() {
        let (url, _) = serve(vec![response(
            "200 OK",
            "",
            b"\xEF\xBB\xBFcaf\xC3\xA9 \xFF",
        )])
        .await;
        assert_eq!(body_of(get(url).await.unwrap()), "caf\u{e9} \u{fffd}");
    }

    #[tokio::test]
    async fn an_oversized_feed_is_refused_while_reading() {
        let fetch_small = |url| async move {
            fetch_any_scheme(&local_client(), url, None, None, 16)
                .await
                .unwrap_err()
                .to_string()
        };
        let (url, _) = serve(vec![response("200 OK", "", FEED.as_bytes())]).await;
        assert!(fetch_small(url).await.contains("too large"));

        // With no declared length, only counting what arrives can catch it.
        let undeclared = format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{FEED}");
        let (url, _) = serve(vec![undeclared.into_bytes()]).await;
        assert!(fetch_small(url).await.contains("too large"));

        // Here the compressed length is what's declared, and the body grows as it is read.
        let headers = "Content-Encoding: gzip\r\n";
        let (url, _) = serve(vec![response("200 OK", headers, GZIPPED_FEED)]).await;
        assert!(fetch_small(url).await.contains("too large"));
    }

    #[tokio::test]
    async fn an_error_status_explains_itself_without_the_address() {
        for (status, expected) in [
            ("403 Forbidden", "still shared"),
            ("404 Not Found", "moved or been deleted"),
            ("503 Service Unavailable", "try again later"),
            ("304 Not Modified", "unexpected answer"),
        ] {
            let (url, _) = serve(vec![response(status, "", b"")]).await;
            let error = get(url).await.unwrap_err();
            assert!(matches!(error, Error::Network(_)));
            let message = error.to_string();
            assert!(message.contains(expected), "{message}");
            assert!(!message.contains("secret-token"), "{message}");
        }
    }

    #[tokio::test]
    async fn redirects_are_followed_up_to_a_limit() {
        let hop = || response("302 Found", "Location: /next.ics\r\n", b"");
        let (url, _) = serve(vec![hop(), response("200 OK", "", FEED.as_bytes())]).await;
        assert_eq!(body_of(get(url).await.unwrap()), FEED);

        let (url, _) = serve((0..=MAX_REDIRECTS).map(|_| hop()).collect()).await;
        let message = get(url).await.unwrap_err().to_string();
        assert!(message.contains("redirects"), "{message}");
    }

    #[tokio::test]
    async fn a_dropped_or_refused_connection_is_a_clear_error_without_the_address() {
        let cut = b"HTTP/1.1 200 OK\r\nContent-Length: 500\r\n\r\nBEGIN:VCALENDAR".to_vec();
        let (url, _) = serve(vec![cut]).await;
        let message = get(url).await.unwrap_err().to_string();
        assert!(message.contains("connection was lost"), "{message}");

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let url = Url::parse(&format!("http://{address}/secret-token.ics")).unwrap();
        let message = get(url).await.unwrap_err().to_string();
        assert!(message.contains("couldn't be reached"), "{message}");
        assert!(!message.contains("secret-token"), "{message}");
    }

    #[tokio::test]
    async fn a_server_that_is_not_secure_is_told_apart_from_one_that_is_not_there() {
        // It answers the TLS greeting in plain text.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
            let _ = socket.read(&mut [0; 1024]).await;
        });
        let url = format!("https://{address}/secret-token.ics");
        let error = fetch(&http_client().unwrap(), &url, None, None).await;
        assert_eq!(error, Err(Error::Network(failure::INSECURE.to_string())));
    }

    #[tokio::test]
    async fn production_fetching_refuses_plain_http() {
        let client = http_client().unwrap();
        // Nothing is listening for either request, so a refusal can only come from the
        // scheme checks: first ours, then the client's own.
        let error = fetch(&client, "http://127.0.0.1:9/a.ics", None, None).await;
        assert!(matches!(error, Err(Error::InvalidData(_))));
        let url = Url::parse("http://127.0.0.1:9/a.ics").unwrap();
        let error = client.get(url).send().await.unwrap_err();
        assert!(error.is_builder(), "{error:?}");
    }
}
