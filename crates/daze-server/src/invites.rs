//! Invite codes.

use daze_proto::UnixSeconds;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};

/// Without I, L, O and U, so that a code can be read out.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Makes a code that creates one account. This is the only time anyone sees it.
pub async fn create(pool: &PgPool, now: UnixSeconds) -> Result<String, sqlx::Error> {
    // 100 bits, so a plain hash is enough: nobody can try them all.
    let mut random = [0u8; 20];
    getrandom::fill(&mut random).expect("the system has randomness");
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

/// Forgives what goes wrong in typing: case, and missing or extra separators.
fn hash(code: &str) -> [u8; 32] {
    let plain: String = code
        .chars()
        .filter(|character| !character.is_whitespace() && *character != '-')
        .map(|character| character.to_ascii_uppercase())
        .collect();
    Sha256::digest(plain).into()
}

/// Uses up a code for an account that exists already in this transaction. The row lock makes
/// a second attempt with the same code wait and then find it used.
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
