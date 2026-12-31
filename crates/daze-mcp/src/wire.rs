//! Mutual token-authentication handshake between the `daze-mcp` helper and Daze.
//! Each step is a single ASCII line exchanged before MCP traffic begins:
//!
//! ```text
//! helper: DAZE-MCP/1 <client ID> <helper nonce>
//! app:    <app nonce> <app proof>
//! helper: <helper proof>
//! app:    READY
//! ```
//!
//! Each proof is an HMAC-SHA256 keyed by the token secret over both nonces, the client ID, the
//! port, and the speaker role. The secret is never transmitted, and the app must prove possession
//! first so an unrelated process bound to the port only sees the client ID and a random nonce.
//! Binding the port into the MAC prevents cross-port relay attacks.
//!
//! Connections that do not start with the protocol prefix are closed silently (including HTTP
//! requests from browsers).

use std::fmt;
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;

/// Environment variables configured by the MCP client for the helper.
pub const TOKEN_VARIABLE: &str = "DAZE_MCP_TOKEN";
pub const PORT_VARIABLE: &str = "DAZE_MCP_PORT";

/// Default loopback port, below the OS ephemeral port range.
pub const DEFAULT_PORT: u16 = 47_653;

/// Total timeout for the handshake.
pub const GREETING_TIME: Duration = Duration::from_secs(5);

const GREETING: &str = "DAZE-MCP/1";
const READY: &str = "READY";
/// Maximum line length accepted during the handshake.
const MAX_LINE: usize = 256;

const TOKEN_PREFIX: &str = "daze_";
const ID_BYTES: usize = 8;
const SECRET_BYTES: usize = 32;
const NONCE_BYTES: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum WireError {
    /// Peer closed the connection (for the helper, Daze did not recognize the token).
    #[error("connection closed")]
    Closed,
    #[error("handshake timed out")]
    TimedOut,
    #[error("unexpected protocol response")]
    NotDaze,
    #[error("authentication failed")]
    WrongProof,
    #[error("random number generation failed: {0}")]
    Random(getrandom::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Public identifier for an assistant client.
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

/// Client credentials: a public ID paired with a shared secret.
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

    /// Formats the token for client configuration.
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
        // All inputs have fixed lengths, preventing framing ambiguity.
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

    /// Verifies the proof in constant time.
    fn check(&self, speaker: Speaker, proof: &str) -> Result<(), WireError> {
        let proof: [u8; 32] = from_hex(proof).ok_or(WireError::NotDaze)?;
        self.mac(speaker)
            .verify_slice(&proof)
            .map_err(|_| WireError::WrongProof)
    }
}

/// Runs the helper side of the handshake for a connection to `port`.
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

/// Runs the app side of the handshake. Unknown clients are closed without a response.
pub async fn admit<S>(
    stream: &mut S,
    port: u16,
    find: impl AsyncFnOnce(ClientId) -> Option<Token>,
) -> Result<ClientId, WireError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    in_time(async {
        // Validate the prefix before reading the rest of the line so non-Daze protocols fail fast.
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

/// Reads one line byte-by-byte so trailing MCP bytes remain buffered in the stream.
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

/// Parses an exact-length lowercase hex string so every value has a canonical encoding.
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
