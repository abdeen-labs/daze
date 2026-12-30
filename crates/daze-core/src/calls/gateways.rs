//! Links that mail gateways rewrite to pass through their own servers.

use base64::Engine as _;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use percent_encoding::percent_decode_str;
use url::Url;

/// A message can pass through more than one gateway.
const MAX_LAYERS: usize = 3;

/// The address a gateway hid, or the URL itself when it isn't a gateway's. Only a web address
/// ever replaces the URL.
pub(super) fn unwrap(mut url: Url) -> Url {
    for _ in 0..MAX_LAYERS {
        let inner = hidden_address(&url)
            .and_then(|address| Url::parse(&address).ok())
            .filter(|inner| matches!(inner.scheme(), "http" | "https"));
        match inner {
            Some(inner) => url = inner,
            None => break,
        }
    }
    url
}

fn hidden_address(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    let parameter = |wanted: &str| {
        url.query_pairs()
            .find(|(name, _)| name == wanted)
            .map(|(_, value)| value.into_owned())
    };
    match host {
        "www.google.com" if url.path() == "/url" => parameter("q"),
        // Barracuda.
        "linkprotect.cudasvc.com" if url.path() == "/url" => parameter("a"),
        // Cisco puts the encoded address last in the path.
        "secure-web.cisco.com" => {
            decode_percent(url.path_segments()?.next_back()?).filter(|text| text.contains("://"))
        }
        "urldefense.com" | "urldefense.proofpoint.com" => {
            let path = url.path();
            if path.starts_with("/v3/") {
                proofpoint_v3(url.as_str())
            } else if path == "/v2/url" {
                let address = parameter("u")?.replace('-', "%").replace('_', "/");
                Some(decode_percent(&address)?.replace("&amp;", "&"))
            } else if path == "/v1/url" {
                parameter("u")
            } else {
                None
            }
        }
        _ if host.ends_with(".safelinks.protection.outlook.com") => parameter("url"),
        _ => None,
    }
}

fn decode_percent(text: &str) -> Option<String> {
    percent_decode_str(text)
        .decode_utf8()
        .ok()
        .map(|text| text.into_owned())
}

/// Version 3 writes `/v3/__<address>__;<characters>!…`, with the characters that its filter
/// replaced in base64. In the address, `*` stands for the next of them, and `**` with a length
/// letter for a run.
fn proofpoint_v3(wrapped: &str) -> Option<String> {
    const LENGTHS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    const URL_SAFE: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::URL_SAFE,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );

    let (_, rest) = wrapped.split_once("/v3/__")?;
    let (address, rest) = rest.split_once("__;")?;
    let encoded = rest.split('!').next().unwrap_or_default();
    let replaced = String::from_utf8(URL_SAFE.decode(encoded).ok()?).ok()?;
    let mut replaced = replaced.chars();

    let address = decode_percent(address)?;
    let mut out = String::with_capacity(address.len());
    let mut chars = address.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '*' {
            out.push(c);
            continue;
        }
        let run = if chars.next_if_eq(&'*').is_some() {
            LENGTHS.find(chars.next()?)? + 2
        } else {
            1
        };
        for _ in 0..run {
            out.push(replaced.next()?);
        }
    }
    Some(out)
}
