//! Invite codes.

use daze_proto::UnixSeconds;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};

/// Crockford Base32 alphabet omitting I, L, O, and U for readability.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Generates a single-use invite code and stores its SHA-256 hash. The plaintext code is
/// returned once and never stored.
pub async fn create(pool: &PgPool, now: UnixSeconds) -> Result<String, sqlx::Error> {
    // 100 bits of entropy makes unsalted SHA-256 resistant to brute force.
    let mut random = [0u8; 20];
    getrandom::fill(&mut random).expect("OS randomness unavailable");
    let code: String = random
        .iter()
        .enumerate()
        .flat_map(|(index, byte)| {
            let symbol = char::from(ALPHABET[usize::from(byte % 32)]);
            (index > 0 && index % 5 == 0)
                .then_some('-')
                .into_iter()
                .chain([symbol])
        })
        .collect();
    sqlx::query("INSERT INTO invites (code_hash, created_at) VALUES ($1, $2)")
        .bind(hash(&code))
        .bind(now)
        .execute(pool)
        .await?;
    Ok(code)
}

/// Normalizes case, whitespace, and hyphens before hashing.
fn hash(code: &str) -> [u8; 32] {
    let plain: String = code
        .chars()
        .filter(|character| !character.is_whitespace() && *character != '-')
        .map(|character| character.to_ascii_uppercase())
        .collect();
    Sha256::digest(plain).into()
}

/// Atomically redeems an invite code for an account created in this transaction. The row lock
/// serializes concurrent attempts with the same code so only one succeeds.
pub(crate) async fn redeem(
    connection: &mut PgConnection,
    code: &str,
    account: [u8; 16],
) -> Result<bool, sqlx::Error> {
    let redeemed = sqlx::query(
        "UPDATE invites SET account_id = $2 WHERE code_hash = $1 AND account_id IS NULL",
    )
    .bind(hash(code))
    .bind(account)
    .execute(connection)
    .await?;
    Ok(redeemed.rows_affected() == 1)
}

pub(crate) async fn is_unused(
    connection: &mut PgConnection,
    code: &str,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM invites WHERE code_hash = $1 AND account_id IS NULL)",
    )
    .bind(hash(code))
    .fetch_one(connection)
    .await
}
