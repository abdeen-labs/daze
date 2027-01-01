//! Tests that need the store's internals. Everything else is in `tests/store.rs`.

use rusqlite::params;

use super::events::{OVERRIDES_SQL, RANGE_SQL};
use super::schema::{CURRENT, Schema};
use super::*;

fn temp_path() -> (std::path::PathBuf, impl Drop) {
    struct Remove(std::path::PathBuf);
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("daze-store-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    (dir.join("daze.db"), Remove(dir))
}

/// Opens the database as a later version of Daze would, whose last upgrade is `sql`.
fn open_later(path: &Path, sql: &str) -> Result<Store> {
    let mut upgrades = CURRENT.upgrades.to_vec();
    upgrades.push(sql);
    Store::open_with(
        path,
        &Schema {
            sql: CURRENT.sql,
            upgrades: &upgrades,
        },
    )
}

/// Every table's columns and foreign keys, and every index and trigger. Ignores column order and
/// spacing, which differ between a new table and one that an upgrade altered.
fn shape(path: &Path) -> Vec<String> {
    let conn = Connection::open(path).unwrap();
    let mut shape: Vec<String> = [
        "SELECT concat_ws('|', t.name, t.wr, t.strict, c.name, c.type, c.\"notnull\", c.dflt_value,
             c.pk, c.hidden)
         FROM pragma_table_list t, pragma_table_xinfo(t.name) c WHERE t.name NOT LIKE 'sqlite_%'",
        "SELECT concat_ws('|', t.name, f.\"from\", f.\"table\", f.\"to\", f.on_update, f.on_delete)
         FROM pragma_table_list t, pragma_foreign_key_list(t.name) f",
        "SELECT concat_ws('|', type, name, tbl_name, sql) FROM sqlite_schema
         WHERE type IN ('index', 'trigger', 'view')",
    ]
    .iter()
    .flat_map(|sql| {
        conn.prepare(sql)
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    })
    .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
    .collect();
    shape.sort();
    shape
}

fn user_version(path: &Path) -> i64 {
    let conn = Connection::open(path).unwrap();
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap()
}

/// A change made in `schema.sql` but not in an upgrade, or the other way around, fails here.
#[test]
fn a_database_from_1_0_ends_up_the_same_as_a_new_one() {
    let (old, _remove_old) = temp_path();
    let conn = Connection::open(&old).unwrap();
    conn.execute_batch(include_str!("testdata/schema-1.0.sql"))
        .unwrap();
    conn.pragma_update(None, "user_version", 1).unwrap();
    conn.execute(
        "INSERT INTO settings (key, json) VALUES ('theme', '\"dark\"')",
        [],
    )
    .unwrap();
    drop(conn);
    let store = Store::open(&old).unwrap();
    assert_eq!(
        store.setting::<String>("theme").unwrap().as_deref(),
        Some("dark")
    );
    drop(store);

    let (new, _remove_new) = temp_path();
    drop(Store::open(&new).unwrap());
    assert_eq!(shape(&old), shape(&new));
    assert_eq!(user_version(&old), user_version(&new));
}

#[test]
fn an_older_database_is_upgraded_and_keeps_its_data() {
    let (path, _remove) = temp_path();
    let store = Store::open(&path).unwrap();
    store.set_setting("theme", "dark").unwrap();
    drop(store);

    let store = open_later(
        &path,
        "ALTER TABLE settings ADD COLUMN note TEXT DEFAULT 'new';",
    )
    .unwrap();
    assert_eq!(
        store.setting::<String>("theme").unwrap().as_deref(),
        Some("dark")
    );
    let note: String = lock(&store.writer)
        .query_row("SELECT note FROM settings", [], |row| row.get(0))
        .unwrap();
    assert_eq!(note, "new");
    assert_eq!(user_version(&path), CURRENT.version() as i64 + 1);
}

#[test]
fn a_failed_upgrade_leaves_the_database_at_its_old_version() {
    let (path, _remove) = temp_path();
    drop(Store::open(&path).unwrap());

    let error = open_later(
        &path,
        "CREATE TABLE half (id INTEGER); SELECT * FROM missing;",
    )
    .unwrap_err();
    assert!(error.to_string().contains("missing"), "{error}");
    assert_eq!(user_version(&path), CURRENT.version() as i64);
    let half = Connection::open(&path)
        .unwrap()
        .prepare("SELECT 1 FROM sqlite_schema WHERE name = 'half'")
        .unwrap()
        .exists([])
        .unwrap();
    assert!(!half);
}

#[test]
fn a_database_from_a_newer_version_is_refused() {
    let (path, _remove) = temp_path();
    drop(open_later(&path, "CREATE TABLE later (id INTEGER);").unwrap());

    let error = Store::open(&path).unwrap_err();
    assert!(
        error.to_string().contains("newer version of Daze"),
        "{error}"
    );
    assert_eq!(user_version(&path), CURRENT.version() as i64 + 1);
}

#[test]
fn connections_use_wal_foreign_keys_and_a_busy_timeout() {
    let (path, _remove) = temp_path();
    let store = Store::open(&path).unwrap();
    let conn = lock(&store.writer);
    let pragma = |name: &str| -> String {
        conn.query_row(
            &format!("SELECT CAST({name} AS TEXT) FROM pragma_{name}"),
            [],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert_eq!(pragma("journal_mode"), "wal");
    assert_eq!(pragma("foreign_keys"), "1");
    let timeout: i64 = conn
        .pragma_query_value(None, "busy_timeout", |row| row.get(0))
        .unwrap();
    assert_eq!(timeout, BUSY_TIMEOUT.as_millis() as i64);
}

#[test]
fn the_range_query_searches_its_index_instead_of_scanning_events() {
    let store = Store::open_in_memory().unwrap();
    for calendars in [None, Some(r#"["a"]"#)] {
        let conn = lock(&store.writer);
        let plan = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {RANGE_SQL}"))
            .unwrap()
            .query_map(params![0, 1, calendars], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert!(
            plan.iter()
                .any(|step| step == "SEARCH events USING INDEX events_by_range (upper_bound>?)"),
            "{plan:?}"
        );
        assert!(
            !plan.iter().any(|step| step.starts_with("SCAN events")),
            "{plan:?}"
        );
    }
}

#[test]
fn finding_a_series_overrides_searches_by_series_and_calendar_without_sorting_them_all() {
    let store = Store::open_in_memory().unwrap();
    let conn = lock(&store.writer);
    let plan = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {OVERRIDES_SQL}"))
        .unwrap()
        .query_map(params!["s", "a"], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(
        plan[0],
        "SEARCH events USING INDEX events_by_series (series_id=? AND calendar_id=?)"
    );
    assert!(
        !plan.iter().any(|s| s == "USE TEMP B-TREE FOR ORDER BY"),
        "{plan:?}"
    );
}
