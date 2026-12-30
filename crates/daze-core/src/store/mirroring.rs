use std::collections::{HashMap, HashSet};

use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, OptionalExtension, params};

use super::events::{self, missing_calendar};
use super::{Store, from_json, skip_damaged, to_json};
use crate::error::Result;
use crate::mirroring::plan::Memory;
use crate::mirroring::uid_prefix;
use crate::model::{CalendarId, Event, Mirror, MirroringRule, MirroringRuleId};

/// How long to look out for copies of a rule that was deleted. Another device can have been
/// offline.
const REMEMBER_ENDED: SignedDuration = SignedDuration::from_hours(60 * 24);

/// What became of a copy that was sent to its provider.
#[derive(Debug, Clone, PartialEq)]
pub enum MirrorNote {
    /// The provider won't take it, for this reason.
    Refused(Mirror, String),
    /// Another device made it first, perhaps from an older version of the source.
    Adopted(Mirror),
    /// An event with this `uid` was deleted.
    Spent(CalendarId, String),
}

/// A rule that was deleted on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndedRule {
    pub rule: MirroringRuleId,
    pub destination: CalendarId,
    /// Whether the copies stay as ordinary events.
    pub keeps: bool,
}

pub(super) fn rules(conn: &Connection) -> Result<Vec<MirroringRule>> {
    let mut statement = conn.prepare_cached("SELECT id, json FROM mirroring_rules ORDER BY id")?;
    let mut rows = statement.query([])?;
    let mut rules = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        rules.extend(skip_damaged(from_json(row, 1, "mirroring rule", &id)));
    }
    Ok(rules)
}

pub(super) fn upsert_rule(conn: &Connection, rule: &MirroringRule) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO mirroring_rules (id, json) VALUES (?1, ?2)
         ON CONFLICT (id) DO UPDATE SET json = excluded.json WHERE json <> excluded.json",
    )?
    .execute([rule.id.as_str(), &to_json(rule)?])?;
    Ok(())
}

pub(super) fn delete_rule(conn: &Connection, id: &MirroringRuleId) -> Result<bool> {
    let deleted = conn.execute("DELETE FROM mirroring_rules WHERE id = ?1", [id.as_str()])? > 0;
    let tag = crate::mirroring::rule_tag(id);
    conn.execute("DELETE FROM mirroring_copies WHERE rule = ?1", [&tag])?;
    conn.execute("DELETE FROM mirroring_confirmed WHERE rule = ?1", [&tag])?;
    Ok(deleted)
}

pub(super) fn confirmed_source(conn: &Connection, rule: &str) -> Result<Option<CalendarId>> {
    let sql = "SELECT calendar_id FROM mirroring_confirmed WHERE rule = ?1";
    let id = conn
        .prepare_cached(sql)?
        .query_row([rule], |row| row.get(0));
    Ok(id.optional()?.map(CalendarId))
}

fn memory(conn: &Connection, rule: &str, source: &str) -> Result<Option<Memory>> {
    let row = conn
        .prepare_cached("SELECT json FROM mirroring_copies WHERE rule = ?1 AND source = ?2")?
        .query_row([rule, source], |row| Ok(from_json(row, 0, "copy", source)))
        .optional()?;
    Ok(row.and_then(skip_damaged))
}

fn set_memory(conn: &Connection, rule: &str, source: &str, memory: Option<&Memory>) -> Result<()> {
    match memory {
        Some(memory) => conn
            .prepare_cached(
                "INSERT INTO mirroring_copies (rule, source, json) VALUES (?1, ?2, ?3)
                 ON CONFLICT (rule, source) DO UPDATE SET json = excluded.json
                 WHERE json <> excluded.json",
            )?
            .execute([rule, source, &to_json(memory)?])?,
        None => conn
            .prepare_cached("DELETE FROM mirroring_copies WHERE rule = ?1 AND source = ?2")?
            .execute([rule, source])?,
    };
    Ok(())
}

pub(super) fn note(conn: &Connection, note: &MirrorNote) -> Result<()> {
    let change = |mark: &Mirror, change: &dyn Fn(&mut Memory)| -> Result<()> {
        // Without one, the rule is gone or this device didn't make the copy.
        let Some(mut memory) = memory(conn, &mark.rule, &mark.source)? else {
            return Ok(());
        };
        change(&mut memory);
        set_memory(conn, &mark.rule, &mark.source, Some(&memory))
    };
    match note {
        MirrorNote::Refused(mark, reason) => {
            change(mark, &|memory| memory.problem = Some(reason.clone()))
        }
        // The next run compares again.
        MirrorNote::Adopted(mark) => change(mark, &|memory| memory.wanted = None),
        MirrorNote::Spent(calendar, uid) => {
            conn.prepare_cached(
                "INSERT INTO mirroring_spent (calendar_id, uid)
                 SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM calendars WHERE id = ?1)
                 ON CONFLICT DO NOTHING",
            )?
            .execute([calendar.as_str(), uid])?;
            Ok(())
        }
    }
}

/// Mirroring rules, and what this device knows about their copies.
impl Store {
    /// Every rule, in an order that is the same on every device.
    pub fn mirroring_rules(&self) -> Result<Vec<MirroringRule>> {
        self.read(|tx| rules(tx))
    }

    /// Stores a rule. The copies it had trouble with are tried again.
    pub fn upsert_mirroring_rule(&self, rule: &MirroringRule) -> Result<()> {
        let tag = crate::mirroring::rule_tag(&rule.id);
        let memories = self.mirror_memories(&tag)?;
        self.write(|tx| {
            upsert_rule(tx, rule)?;
            for (source, _) in memories.iter().filter(|(_, it)| it.problem.is_some()) {
                set_memory(tx, &tag, source, Some(&Memory::default()))?;
            }
            Ok(())
        })
    }

    /// Returns whether the rule existed. Its copies stay.
    pub fn delete_mirroring_rule(&self, id: &MirroringRuleId) -> Result<bool> {
        self.write(|tx| delete_rule(tx, id))
    }

    /// Every event in a calendar whose `uid` says that a rule made it, by the rule's part of the
    /// mark. The caller checks whether that is true. Copies that lost their mark are among them,
    /// and so are those that a deleted rule let go of.
    pub fn mirrored_events(&self, calendar: &CalendarId, rule: &str) -> Result<Vec<Event>> {
        let from = uid_prefix(rule);
        // The first text after every one that begins with it: '~' follows all that an ID holds.
        let to = format!("{from}~");
        self.read(|tx| {
            events::read_events(
                tx,
                "SELECT id, json FROM events WHERE calendar_id = ?1 AND uid >= ?2 AND uid < ?3
                 ORDER BY uid, occurrence_key, id",
                [calendar.as_str(), &from, &to],
            )
        })
    }

    pub fn mirror_memories(&self, rule: &str) -> Result<HashMap<String, Memory>> {
        self.read(|tx| {
            let mut statement =
                tx.prepare_cached("SELECT source, json FROM mirroring_copies WHERE rule = ?1")?;
            let mut rows = statement.query([rule])?;
            let mut memories = HashMap::new();
            while let Some(row) = rows.next()? {
                let source: String = row.get(0)?;
                if let Some(memory) = skip_damaged(from_json(row, 1, "copy", &source)) {
                    memories.insert(source, memory);
                }
            }
            Ok(memories)
        })
    }

    /// `None` forgets.
    pub fn set_mirror_memories<'a>(
        &self,
        rule: &str,
        memories: impl Iterator<Item = (&'a String, Option<&'a Memory>)>,
    ) -> Result<()> {
        self.write(|tx| {
            for (source, memory) in memories {
                set_memory(tx, rule, source, memory)?;
            }
            Ok(())
        })
    }

    /// The `uid`s that can't be used again in a calendar.
    pub fn spent_uids(&self, calendar: &CalendarId) -> Result<HashSet<String>> {
        self.read(|tx| {
            let mut statement =
                tx.prepare_cached("SELECT uid FROM mirroring_spent WHERE calendar_id = ?1")?;
            let rows = statement.query_map([calendar.as_str()], |row| row.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Remembers that a rule was deleted here. A calendar that no longer exists has no copies to
    /// look out for.
    pub fn end_mirroring_rule(&self, ended: &EndedRule, now: Timestamp) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "INSERT INTO mirroring_ended (rule, calendar_id, keeps, ended_at)
                 VALUES (?1, ?2, ?3, ?4) ON CONFLICT (rule) DO NOTHING",
                params![
                    ended.rule.as_str(),
                    ended.destination.as_str(),
                    ended.keeps,
                    now.as_microsecond()
                ],
            )
            .map_err(|e| missing_calendar(e, &ended.destination))?;
            Ok(())
        })
    }

    pub fn ended_mirroring_rules(&self, now: Timestamp) -> Result<Vec<EndedRule>> {
        let since = now.checked_sub(REMEMBER_ENDED).unwrap_or(Timestamp::MIN);
        self.read(|tx| {
            let mut statement = tx.prepare_cached(
                "SELECT rule, calendar_id, keeps FROM mirroring_ended WHERE ended_at > ?1",
            )?;
            let rows = statement.query_map([since.as_microsecond()], |row| {
                Ok(EndedRule {
                    rule: MirroringRuleId(row.get(0)?),
                    destination: CalendarId(row.get(1)?),
                    keeps: row.get(2)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// The source calendar that the user chose or confirmed for a rule on this device.
    pub fn confirmed_mirroring_source(&self, rule: &str) -> Result<Option<CalendarId>> {
        self.read(|tx| confirmed_source(tx, rule))
    }

    pub fn confirm_mirroring_source(&self, rule: &str, calendar: &CalendarId) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "INSERT INTO mirroring_confirmed (rule, calendar_id) VALUES (?1, ?2)
                 ON CONFLICT (rule) DO UPDATE SET calendar_id = excluded.calendar_id
                 WHERE calendar_id <> excluded.calendar_id",
                [rule, calendar.as_str()],
            )
            .map_err(|e| missing_calendar(e, calendar))?;
            Ok(())
        })
    }
}
