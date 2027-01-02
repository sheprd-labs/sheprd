//! One-time normalization of legacy Windows verbatim (`\\?\`) path keys.

use crate::Result;
use rusqlite::{Connection, Transaction, TransactionBehavior, params};

const VERBATIM_COLUMNS: &[(&str, &str)] = &[
    ("repos", "path"),
    ("approvals", "path"),
    ("switches", "path"),
    ("scripts", "path"),
    ("scripts", "repo"),
    ("cursors", "path"),
    ("runs", "path"),
    ("agents", "path"),
    ("requests", "path"),
    ("dispatches", "script"),
    ("hooks", "path"),
    ("hook_deliveries", "path"),
    ("graph_tasks", "path"),
];

fn has_verbatim_windows_paths(connection: &Connection) -> Result<bool> {
    for (table, column) in VERBATIM_COLUMNS {
        let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE SUBSTR({column}, 1, 4) = ?1)");
        if connection.query_row(&sql, [r"\\?\"], |row| row.get::<_, bool>(0))? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn migrate_hooks(transaction: &Transaction<'_>, plain: &str, old: &str) -> Result<()> {
    let names = {
        let mut statement =
            transaction.prepare("SELECT DISTINCT name FROM hooks WHERE path = ?1")?;
        let rows = statement.query_map([old], |row| row.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for name in names {
        let moved = transaction.execute(
            "UPDATE OR IGNORE hooks SET path = ?1 WHERE path = ?2 AND name = ?3",
            params![plain, old, name],
        )?;
        if moved > 0 {
            transaction.execute(
                "UPDATE hook_deliveries SET path = ?1 WHERE path = ?2 AND name = ?3",
                params![plain, old, name],
            )?;
        }
    }
    Ok(())
}

/// Migrates plain Windows `\\?\` path keys across all automation tables in one
/// `BEGIN IMMEDIATE` transaction so approvals, switches, and history stay
/// attached after stripping verbatim prefixes. Paths that require the prefix
/// (such as trailing dots/spaces, `GLOBALROOT`, or `>= MAX_PATH`) stay as-is.
pub(super) fn normalize_windows_verbatim_paths(connection: &mut Connection) -> Result<()> {
    if !has_verbatim_windows_paths(connection)? {
        return Ok(());
    }
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (table, column) in VERBATIM_COLUMNS {
        let query =
            format!("SELECT DISTINCT {column} FROM {table} WHERE SUBSTR({column}, 1, 4) = ?1");
        let old_paths = {
            let mut statement = transaction.prepare(&query)?;
            let rows = statement.query_map([r"\\?\"], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for old in old_paths {
            let plain = crate::paths::strip_windows_verbatim_prefix(&old).into_owned();
            if plain == old {
                continue;
            }
            match (*table, *column) {
                ("approvals", "path") => {
                    transaction.execute(
                        "INSERT INTO approvals (path, hash, approved_at, by)
                         SELECT ?1, hash, approved_at, by FROM approvals WHERE path = ?2
                         ON CONFLICT (path) DO UPDATE SET
                             hash = excluded.hash,
                             approved_at = excluded.approved_at,
                             by = excluded.by
                         WHERE excluded.approved_at > approvals.approved_at",
                        params![plain, old],
                    )?;
                    transaction.execute("DELETE FROM approvals WHERE path = ?1", params![old])?;
                }
                ("switches", "path") => {
                    transaction.execute(
                        "INSERT INTO switches (path, paused, disabled, reason)
                         SELECT ?1, paused, disabled, reason FROM switches WHERE path = ?2
                         ON CONFLICT (path) DO UPDATE SET
                             paused = MAX(switches.paused, excluded.paused),
                             disabled = MAX(switches.disabled, excluded.disabled),
                             reason = COALESCE(switches.reason, excluded.reason)",
                        params![plain, old],
                    )?;
                    transaction.execute("DELETE FROM switches WHERE path = ?1", params![old])?;
                }
                ("runs", "path") => {
                    transaction.execute(
                        "UPDATE OR IGNORE runs SET path = ?1 WHERE path = ?2",
                        params![plain, old],
                    )?;
                    transaction.execute(
                        "DELETE FROM runs
                         WHERE path = ?1
                           AND NOT EXISTS (SELECT 1 FROM steps WHERE run = runs.id)
                           AND NOT EXISTS (SELECT 1 FROM agents WHERE run = runs.id)
                           AND NOT EXISTS (SELECT 1 FROM agent_days WHERE run = runs.id)
                           AND NOT EXISTS (SELECT 1 FROM graph_tasks WHERE run = runs.id)",
                        params![old],
                    )?;
                }
                ("hooks", "path") => {
                    migrate_hooks(&transaction, &plain, &old)?;
                }
                ("hook_deliveries", "path") => {
                    transaction.execute(
                        "UPDATE hook_deliveries
                         SET path = ?1
                         WHERE path = ?2
                           AND NOT EXISTS (
                               SELECT 1 FROM hooks h
                               WHERE h.path = ?2 AND h.name = hook_deliveries.name
                           )
                           AND NOT EXISTS (
                               SELECT 1 FROM hooks h
                               WHERE h.path = ?1 AND h.name = hook_deliveries.name
                           )",
                        params![plain, old],
                    )?;
                }
                ("repos", "path")
                | ("scripts", "path")
                | ("cursors", "path")
                | ("dispatches", "script") => {
                    let update =
                        format!("UPDATE OR IGNORE {table} SET {column} = ?1 WHERE {column} = ?2");
                    let delete = format!("DELETE FROM {table} WHERE {column} = ?1");
                    transaction.execute(&update, params![plain, old])?;
                    transaction.execute(&delete, params![old])?;
                }
                _ => {
                    let update = format!("UPDATE {table} SET {column} = ?1 WHERE {column} = ?2");
                    transaction.execute(&update, params![plain, old])?;
                }
            }
        }
    }
    transaction.commit()?;
    Ok(())
}
