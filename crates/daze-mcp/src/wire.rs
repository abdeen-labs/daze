//! How the helper and the app prove to each other that they hold the same token, before any
//! protocol message passes. Everything is one line of ASCII text:
//!
//! ```text
//! helper: DAZE-MCP/1 <client ID> <helper's nonce>
//! app:    <app's nonce> <app's proof>
//! helper: <helper's proof>
//! app:    READY
//! ```
//!
//! A proof is an HMAC-SHA256 under the token's secret over both nonces, the client ID, the port
//! and who is speaking. The secret itself is never sent, and the app has to prove itself first,
//! so a program that sits on the port learns a client ID and a random number. The port is part
//! of the proof so that such a program can't pass the exchange on to Daze on another port.
//!
//! Anything that doesn't begin like this gets no answer, which includes a browser's request.

use std::fmt;
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;

/// The variables that a client's configuration sets for the helper.
pub const TOKEN_VARIABLE: &str = "DAZE_MCP_TOKEN";
pub const PORT_VARIABLE: &str = "DAZE_MCP_PORT";

/// The port unless the user chose another one. Below the range that systems hand out on their own.
pub const DEFAULT_PORT: u16 = 47_653;

/// How long the whole exchange may take.
pub const GREETING_TIME: Duration = Duration::from_secs(5);

const GREETING: &str = "DAZE-MCP/1";
const READY: &str = "READY";
/// Longer than any line of the exchange.
const MAX_LINE: usize = 256;

const TOKEN_PREFIX: &str = "daze_";
const ID_BYTES: usize = 8;
const SECRET_BYTES: usize = 32;
const NONCE_BYTES: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum WireError {
    /// The other side closed the connection. For the helper: Daze doesn't know this token.
    #[error("the connection was closed")]
    Closed,
    #[error("the other side didn't answer in time")]
    TimedOut,
    #[error("the other side doesn't speak this protocol")]
    NotDaze,
    #[error("the other side doesn't hold the token")]
    WrongProof,
    #[error("no random numbers: {0}")]
    Random(getrandom::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Names a client. It isn't a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientId(String);

impl ClientId {
    pub fn parse(text: &str) -> Option<Self> {
        from_hex::<ID_BYTES>(text)?;
        Some(Self(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a client holds: its ID and a secret that only it and Daze know.
#[derive(Clone, PartialEq, Eq)]
pub struct Token {
    pub id: ClientId,
    secret: [u8; SECRET_BYTES],
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Token({})", self.id.0)
    }
}

impl Token {
    pub fn generate() -> Result<Self, WireError> {
        Ok(Self {
            id: ClientId(to_hex(&random::<ID_BYTES>()?)),
            secret: random()?,
        })
    }

    /// The text that goes into the client's configuration.
    pub fn text(&self) -> String {
        format!("{TOKEN_PREFIX}{}_{}", self.id.0, to_hex(&self.secret))
    }

    pub fn parse(text: &str) -> Option<Self> {
        let (id, secret) = text.trim().strip_prefix(TOKEN_PREFIX)?.split_once('_')?;
        Some(Self {
            id: ClientId::parse(id)?,
            secret: from_hex(secret)?,
        })
    }
}

#[derive(Clone, Copy)]
enum Speaker {
    App,
    Helper,
}

struct Exchange<'a> {
    token: &'a Token,
    port: u16,
    helper_nonce: &'a [u8; NONCE_BYTES],
    app_nonce: &'a [u8; NONCE_BYTES],
}

impl Exchange<'_> {
    fn mac(&self, speaker: Speaker) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.token.secret)
            .expect("HMAC takes a key of any length");
        // Every part has a fixed length, so two exchanges can't run together into one text.
        mac.update(match speaker {
            Speaker::App => b"daze-mcp/1 app   ",
            Speaker::Helper => b"daze-mcp/1 helper",
        });
        mac.update(self.token.id.0.as_bytes());
        mac.update(&self.port.to_be_bytes());
        mac.update(self.helper_nonce);
        mac.update(self.app_nonce);
        mac
    }

    fn proof(&self, speaker: Speaker) -> String {
        to_hex(&self.mac(speaker).finalize().into_bytes())
    }

    /// Compares in constant time.
    fn check(&self, speaker: Speaker, proof: &str) -> Result<(), WireError> {
        let proof: [u8; 32] = from_hex(proof).ok_or(WireError::NotDaze)?;
        self.mac(speaker)
            .verify_slice(&proof)
            .map_err(|_| WireError::WrongProof)
    }
}

/// The helper's side. `port` is the one it connected to.
pub async fn greet<S>(stream: &mut S, token: &Token, port: u16) -> Result<(), WireError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    in_time(async {
        let helper_nonce = random()?;
        let id = token.id.as_str();
        send(
            stream,
            &format!("{GREETING} {id} {}", to_hex(&helper_nonce)),
        )
        .await?;
        let answer = receive(stream).await?;
        let (app_nonce, proof) = answer.split_once(' ').ok_or(WireError::NotDaze)?;
        let exchange = Exchange {
            token,
            port,
            helper_nonce: &helper_nonce,
            app_nonce: &from_hex(app_nonce).ok_or(WireError::NotDaze)?,
        };
        exchange.check(Speaker::App, proof)?;
        send(stream, &exchange.proof(Speaker::Helper)).await?;
        if receive(stream).await? == READY {
            Ok(())
        } else {
            Err(WireError::NotDaze)
        }
    })
    .await
}

/// The app's side. `find` gives the token of a client that is still allowed in. An unknown
/// client gets no answer.
pub async fn admit<S>(
    stream: &mut S,
    port: u16,
    find: impl AsyncFnOnce(ClientId) -> Option<Token>,
) -> Result<ClientId, WireError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    in_time(async {
        // Checked before the rest of the line arrives, so that other protocols end here.
        let mut start = [0; GREETING.len() + 1];
        stream.read_exact(&mut start).await.map_err(closed)?;
        if start[..GREETING.len()] != *GREETING.as_bytes() || start[GREETING.len()] != b' ' {
            return Err(WireError::NotDaze);
        }
        let line = receive(stream).await?;
        let (id, helper_nonce) = line.split_once(' ').ok_or(WireError::NotDaze)?;
        let id = ClientId::parse(id).ok_or(WireError::NotDaze)?;
        let helper_nonce = from_hex(helper_nonce).ok_or(WireError::NotDaze)?;
        let token = find(id).await.ok_or(WireError::WrongProof)?;
        let app_nonce = random()?;
        let exchange = Exchange {
            token: &token,
            port,
            helper_nonce: &helper_nonce,
            app_nonce: &app_nonce,
        };
        let proof = exchange.proof(Speaker::App);
        send(stream, &format!("{} {proof}", to_hex(&app_nonce))).await?;
        exchange.check(Speaker::Helper, &receive(stream).await?)?;
        send(stream, READY).await?;
        Ok(token.id.clone())
    })
    .await
}

async fn in_time<T>(exchange: impl Future<Output = Result<T, WireError>>) -> Result<T, WireError> {
    timeout(GREETING_TIME, exchange)
        .await
        .unwrap_or(Err(WireError::TimedOut))
}

async fn send(stream: &mut (impl AsyncWrite + Unpin), line: &str) -> Result<(), WireError> {
    stream.write_all(format!("{line}\n").as_bytes()).await?;
    Ok(stream.flush().await?)
}

/// Reads one line a byte at a time, so that nothing after it is taken from the stream.
async fn receive(stream: &mut (impl AsyncRead + Unpin)) -> Result<String, WireError> {
    let mut line = Vec::new();
    loop {
        match stream.read_u8().await.map_err(closed)? {
            b'\n' => return String::from_utf8(line).map_err(|_| WireError::NotDaze),
            _ if line.len() == MAX_LINE => return Err(WireError::NotDaze),
            byte => line.push(byte),
        }
    }
}

fn closed(error: std::io::Error) -> WireError {
    match error.kind() {
        std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset => {
            WireError::Closed
        }
        _ => WireError::Io(error),
    }
}

fn random<const N: usize>() -> Result<[u8; N], WireError> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(WireError::Random)?;
    Ok(bytes)
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Only the exact length, and only lowercase, so that one value has one spelling.
fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if pairs.len() != N || !rest.is_empty() {
        return None;
    }
    let mut bytes = [0; N];
    for (byte, [high, low]) in bytes.iter_mut().zip(pairs) {
        *byte = digit(*high)? << 4 | digit(*low)?;
    }
    Some(bytes)
}
