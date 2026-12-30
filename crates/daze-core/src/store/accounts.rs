use rusqlite::OptionalExtension;

use super::{Store, from_json, skip_damaged, to_json};
use crate::error::{Error, Result};
use crate::model::{Account, AccountId, CalendarId};

impl Store {
    /// Every signed-in account, oldest first.
    pub fn accounts(&self) -> Result<Vec<Account>> {
        self.read(|tx| {
            let mut statement =
                tx.prepare_cached("SELECT id, json FROM accounts ORDER BY rowid")?;
            let mut rows = statement.query([])?;
            let mut accounts = Vec::new();
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                accounts.extend(skip_damaged(from_json(row, 1, "account", &id)));
            }
            Ok(accounts)
        })
    }

    pub fn account(&self, id: &AccountId) -> Result<Option<Account>> {
        self.read(|tx| {
            tx.prepare_cached("SELECT json FROM accounts WHERE id = ?1")?
                .query_row([id.as_str()], |row| {
                    Ok(from_json(row, 0, "account", id.as_str()))
                })
                .optional()?
                .transpose()
        })
    }

    pub fn upsert_account(&self, account: &Account) -> Result<()> {
        let json = to_json(account)?;
        self.write(|tx| {
            tx.execute(
                "INSERT INTO accounts (id, json) VALUES (?1, ?2)
                 ON CONFLICT (id) DO UPDATE SET json = excluded.json
                 WHERE json <> excluded.json",
                [account.id.as_str(), &json],
            )?;
            Ok(())
        })
    }

    /// Changes a stored account in one transaction. [`Error::NotFound`] if it was signed out
    /// in the meantime, so a sync that ends late can't bring it back.
    pub fn update_account(
        &self,
        id: &AccountId,
        change: impl FnOnce(&mut Account),
    ) -> Result<Account> {
        self.write(|tx| {
            let mut account: Account = tx
                .prepare_cached("SELECT json FROM accounts WHERE id = ?1")?
                .query_row([id.as_str()], |row| {
                    Ok(from_json(row, 0, "account", id.as_str()))
                })
                .optional()?
                .transpose()?
                .ok_or_else(|| Error::NotFound(format!("account {id}")))?;
            let before = account.clone();
            change(&mut account);
            account.id = before.id.clone();
            if account != before {
                tx.execute(
                    "UPDATE accounts SET json = ?2 WHERE id = ?1",
                    [id.as_str(), &to_json(&account)?],
                )?;
            }
            Ok(account)
        })
    }

    /// Deletes the account with its calendars, their events, settings and unsent edits, all or
    /// nothing. Returns the calendars that went with it.
    pub fn delete_account(&self, id: &AccountId) -> Result<Vec<CalendarId>> {
        self.write(|tx| {
            let calendars = tx
                .prepare("SELECT id FROM calendars WHERE json_extract(json, '$.account_id') = ?1")?
                .query_map([id.as_str()], |row| row.get(0).map(CalendarId))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for calendar in &calendars {
                tx.execute("DELETE FROM calendars WHERE id = ?1", [calendar.as_str()])?;
            }
            tx.execute("DELETE FROM accounts WHERE id = ?1", [id.as_str()])?;
            Ok(calendars)
        })
    }
}
