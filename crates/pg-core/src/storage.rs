use crate::vault;
use rusqlite::{params, Connection, Row};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
pub enum Environment {
    #[default]
    Local,
    Staging,
    Prod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowThresholds {
    pub notice: u64,
    pub confirm: u64,
    pub transaction: u64,
}

impl Default for RowThresholds {
    fn default() -> Self {
        Self {
            notice: 10,
            confirm: 100,
            transaction: 1000,
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub group: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub tls: bool,
    pub environment: Environment,
    pub guard: bool,
    pub read_only: bool,
    pub has_password: bool,
    #[serde(default)]
    pub thresholds: RowThresholds,
}

impl Profile {
    fn validate(&self) -> Result<(), String> {
        let t = self.thresholds;
        if t.notice > t.confirm || t.confirm > t.transaction || t.transaction > 1_000_000_000 {
            return Err(
                "Row limits must satisfy 0 ≤ notice ≤ confirmation ≤ transaction ≤ 1,000,000,000."
                    .into(),
            );
        }
        if self.port == 0
            || [&self.name, &self.host, &self.user, &self.database]
                .iter()
                .any(|s| s.trim().is_empty() || s.contains('\0'))
        {
            return Err("Name, host, port, database and user are required.".into());
        }
        if self.host.contains("://") || self.host.contains('@') {
            return Err("Use a hostname or IP address, without credentials.".into());
        }
        Ok(())
    }

    fn same_target(&self, other: &Self) -> bool {
        self.host == other.host
            && self.user == other.user
            && self.port == other.port
            && self.database == other.database
            && self.tls == other.tls
    }

    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let environment = match row.get::<_, String>(8)?.as_str() {
            "Local" => Environment::Local,
            "Staging" => Environment::Staging,
            "Prod" => Environment::Prod,
            _ => return Err(rusqlite::Error::InvalidQuery),
        };
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            group: row.get(2)?,
            host: row.get(3)?,
            port: row.get(4)?,
            database: row.get(5)?,
            user: row.get(6)?,
            tls: row.get(7)?,
            environment,
            guard: environment == Environment::Prod || row.get(9)?,
            read_only: environment == Environment::Prod || row.get(10)?,
            has_password: row.get(11)?,
            thresholds: RowThresholds {
                notice: row.get(12)?,
                confirm: row.get(13)?,
                transaction: row.get(14)?,
            },
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HistorySource {
    Editor,
    DraftDiff,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    id: i64,
    sql: String,
    timestamp: String,
    duration_ms: u64,
    success: bool,
    source: HistorySource,
}

pub struct Store(Connection);
const COLUMNS: &str = "id,name,group_name,host,port,db,username,tls,environment,guard,read_only,has_password,notice_rows,confirm_rows,transaction_rows";

fn storage_error(_: rusqlite::Error) -> String {
    "Cannot access the local SQLite database.".into()
}

fn migrate_profiles(db: &Connection) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    let defaults = RowThresholds::default();
    for (column, value) in [
        ("notice_rows", defaults.notice),
        ("confirm_rows", defaults.confirm),
        ("transaction_rows", defaults.transaction),
    ] {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('profiles') WHERE name=?)",
            [column],
            |row| row.get(0),
        )?;
        if !exists {
            tx.execute_batch(&format!(
                "ALTER TABLE profiles ADD COLUMN {column} INTEGER NOT NULL DEFAULT {value}"
            ))?;
        }
    }
    // No saved profile, including one unlocked in an older release, is a grant.
    tx.execute("UPDATE profiles SET guard=1,read_only=1 WHERE environment='Prod' AND (guard<>1 OR read_only<>1)", [])?;
    tx.commit()
}

fn migrate_history(db: &Connection) -> rusqlite::Result<()> {
    let has_source: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('history') WHERE name='source')",
        [],
        |row| row.get(0),
    )?;
    if !has_source {
        // Existing history came exclusively from the SQL editor.
        db.execute_batch(
            "ALTER TABLE history ADD COLUMN source TEXT NOT NULL DEFAULT 'editor'
             CHECK(source IN ('editor','draftDiff'));",
        )?;
    }
    Ok(())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, String> {
        let db = Connection::open(path).map_err(storage_error)?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             PRAGMA secure_delete=ON;
             CREATE TABLE IF NOT EXISTS profiles (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, group_name TEXT NOT NULL,
                host TEXT NOT NULL, port INTEGER NOT NULL, db TEXT NOT NULL, username TEXT NOT NULL,
                tls INTEGER NOT NULL, environment TEXT NOT NULL CHECK(environment IN ('Local','Staging','Prod')),
                guard INTEGER NOT NULL, read_only INTEGER NOT NULL, has_password INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS history (
                id INTEGER PRIMARY KEY, profile TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
                sql TEXT NOT NULL, timestamp TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
                duration_ms INTEGER NOT NULL, success INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS profile_history ON history(profile,id);"
        ).map_err(storage_error)?;
        migrate_profiles(&db).map_err(storage_error)?;
        migrate_history(&db).map_err(storage_error)?;
        Ok(Self(db))
    }

    pub fn list(&self) -> Result<Vec<Profile>, String> {
        let mut stmt = self
            .0
            .prepare(&format!(
                "SELECT {COLUMNS} FROM profiles ORDER BY group_name,name,id"
            ))
            .map_err(storage_error)?;
        let rows = stmt
            .query_map([], Profile::from_row)
            .map_err(storage_error)?;
        rows.collect::<Result<_, _>>().map_err(storage_error)
    }

    pub fn profile(&self, id: &str) -> Result<Profile, String> {
        Uuid::parse_str(id).map_err(|_| "Invalid connection ID.")?;
        self.0
            .query_row(
                &format!("SELECT {COLUMNS} FROM profiles WHERE id=?"),
                [id],
                Profile::from_row,
            )
            .map_err(|_| "Connection no longer available.".into())
    }

    pub fn password(&self, p: &Profile) -> Result<Option<String>, String> {
        if !p.has_password {
            return Ok(None);
        }
        vault::get(&p.id)?
            .map(Some)
            .ok_or_else(|| "Password missing from the system vault. Edit this connection.".into())
    }

    fn previous(&self, p: &Profile, password: Option<&str>) -> Result<Option<Profile>, String> {
        p.validate()?;
        if p.id.is_empty() {
            return Ok(None);
        }
        let old = self.profile(&p.id)?;
        if old.has_password && password.is_none() && !old.same_target(p) {
            return Err("Target changed. Re-enter or clear the saved password.".into());
        }
        Ok(Some(old))
    }

    pub fn test_password(
        &self,
        p: &Profile,
        password: Option<String>,
    ) -> Result<Option<String>, String> {
        let old = self.previous(p, password.as_deref())?;
        match (password, old) {
            (None, Some(old)) => self.password(&old),
            (value, _) => Ok(value.filter(|s| !s.is_empty())),
        }
    }

    /// None preserves the vault entry. An explicitly empty password removes it.
    pub fn save(&mut self, mut p: Profile, password: Option<String>) -> Result<Profile, String> {
        let old = self.previous(&p, password.as_deref())?;
        if old.is_none() {
            p.id = Uuid::new_v4().to_string();
        }
        if p.environment == Environment::Prod {
            p.guard = true;
            p.read_only = true;
        }
        let had_secret = old.as_ref().is_some_and(|q| q.has_password);
        p.has_password = password.as_ref().map_or(had_secret, |s| !s.is_empty());
        let tx = self.0.transaction().map_err(storage_error)?;
        tx.execute(
            &format!(
                "INSERT INTO profiles ({COLUMNS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
            ON CONFLICT(id) DO UPDATE SET name=excluded.name, group_name=excluded.group_name,
            host=excluded.host, port=excluded.port, db=excluded.db, username=excluded.username,
            tls=excluded.tls, environment=excluded.environment, guard=excluded.guard,
            read_only=excluded.read_only, has_password=excluded.has_password,
            notice_rows=excluded.notice_rows, confirm_rows=excluded.confirm_rows,
            transaction_rows=excluded.transaction_rows"
            ),
            params![
                p.id,
                p.name,
                p.group,
                p.host,
                p.port,
                p.database,
                p.user,
                p.tls,
                format!("{:?}", p.environment),
                p.guard,
                p.read_only,
                p.has_password,
                p.thresholds.notice,
                p.thresholds.confirm,
                p.thresholds.transaction
            ],
        )
        .map_err(storage_error)?;
        if old
            .as_ref()
            .is_some_and(|q| !q.same_target(&p) || q.environment != p.environment)
        {
            tx.execute("DELETE FROM history WHERE profile=?", [&p.id])
                .map_err(storage_error)?;
        }
        commit_with_password(tx, &p.id, had_secret, password.as_deref())?;
        Ok(p)
    }

    pub fn delete(&mut self, id: &str) -> Result<(), String> {
        let old = self.profile(id)?;
        let tx = self.0.transaction().map_err(storage_error)?;
        tx.execute("DELETE FROM profiles WHERE id=?", [id])
            .map_err(storage_error)?;
        commit_with_password(tx, id, old.has_password, Some(""))
    }

    pub fn record(
        &mut self,
        id: &str,
        sql: &str,
        duration_ms: u64,
        success: bool,
        source: HistorySource,
    ) -> Result<(), String> {
        // Best-effort exclusion. Arbitrary SQL can still contain private literals.
        if sql.len() > 64 * 1024 {
            return Ok(());
        }
        let lowercase = sql.to_ascii_lowercase();
        if [
            "password",
            "secret",
            "token",
            "postgres://",
            "postgresql://",
            "credential",
            "api_key",
        ]
        .iter()
        .any(|marker| lowercase.contains(marker))
        {
            return Ok(());
        }
        let source = match source {
            HistorySource::Editor => "editor",
            HistorySource::DraftDiff => "draftDiff",
        };
        let tx = self.0.transaction().map_err(storage_error)?;
        tx.execute(
            "INSERT INTO history(profile,sql,duration_ms,success,source) VALUES(?,?,?,?,?)",
            params![id, sql, duration_ms, success, source],
        )
        .map_err(storage_error)?;
        tx.execute("DELETE FROM history WHERE id IN (SELECT id FROM history WHERE profile=? ORDER BY id DESC LIMIT -1 OFFSET 100)", [id]).map_err(storage_error)?;
        tx.commit().map_err(storage_error)
    }

    pub fn history(&self, id: &str) -> Result<Vec<HistoryEntry>, String> {
        let mut stmt = self
            .0
            .prepare(
                "SELECT id,sql,timestamp,duration_ms,success,source FROM history
             WHERE profile=? ORDER BY id DESC LIMIT 100",
            )
            .map_err(storage_error)?;
        let rows = stmt
            .query_map([id], |r| {
                Ok(HistoryEntry {
                    id: r.get(0)?,
                    sql: r.get(1)?,
                    timestamp: r.get(2)?,
                    duration_ms: r.get(3)?,
                    success: r.get(4)?,
                    source: match r.get::<_, String>(5)?.as_str() {
                        "editor" => HistorySource::Editor,
                        "draftDiff" => HistorySource::DraftDiff,
                        _ => return Err(rusqlite::Error::InvalidQuery),
                    },
                })
            })
            .map_err(storage_error)?;
        rows.collect::<Result<_, _>>().map_err(storage_error)
    }

    pub fn clear_history(&self, id: &str) -> Result<(), String> {
        self.0
            .execute("DELETE FROM history WHERE profile=?", [id])
            .map_err(storage_error)?;
        Ok(())
    }
}

// SQLite and the OS vault have no shared transaction. Compensate if COMMIT fails.
fn commit_with_password(
    tx: rusqlite::Transaction<'_>,
    id: &str,
    had_secret: bool,
    password: Option<&str>,
) -> Result<(), String> {
    let Some(secret) = password else {
        return tx.commit().map_err(storage_error);
    };
    if secret.is_empty() && !had_secret {
        return tx.commit().map_err(storage_error);
    }
    let previous = if had_secret { vault::get(id)? } else { None };
    if secret.is_empty() {
        vault::remove(id)?;
    } else {
        vault::set(id, secret)?;
    }
    if let Err(err) = tx.commit() {
        match previous {
            Some(value) => vault::set(id, &value)?,
            None => vault::remove(id)?,
        }
        return Err(storage_error(err));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn local() -> Profile {
        Profile {
            name: "Test".into(),
            group: "Dev".into(),
            database: "postgres".into(),
            user: "pg".into(),
            host: "localhost".into(),
            port: 5432,
            ..Profile::default()
        }
    }

    #[test]
    fn prod_defaults_cannot_be_skipped_by_the_renderer() {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        let mut p = db.save(local(), None).unwrap();
        p.environment = Environment::Prod;
        let mut p = db.save(p, None).unwrap();
        assert!(p.read_only && p.guard);
        p.read_only = false;
        p.guard = false;
        let p = db.save(p, None).unwrap();
        assert!(p.read_only && p.guard);
        assert_eq!(db.list().unwrap(), vec![p.clone()]);
        let changed = Profile {
            host: "another.host".into(),
            ..p
        };
        assert!(db.save(changed, None).unwrap().read_only);
    }

    #[test]
    fn upgrade_locks_old_prod_profiles_and_keeps_per_connection_limits() {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        let mut local = db.save(local(), None).unwrap();
        let prod = db
            .save(
                Profile {
                    id: String::new(),
                    environment: Environment::Prod,
                    ..local.clone()
                },
                None,
            )
            .unwrap();
        db.0.execute_batch(
            "ALTER TABLE profiles DROP COLUMN notice_rows;
                            ALTER TABLE profiles DROP COLUMN confirm_rows;
                            ALTER TABLE profiles DROP COLUMN transaction_rows;
                            UPDATE profiles SET read_only=0, guard=0 WHERE environment='Prod'",
        )
        .unwrap();
        migrate_profiles(&db.0).unwrap();
        assert_eq!(db.profile(&prod.id).unwrap(), prod);
        assert_eq!(db.profile(&local.id).unwrap(), local);
        local.thresholds = RowThresholds {
            notice: 0,
            confirm: 2,
            transaction: 3,
        };
        db.save(local.clone(), None).unwrap();
        migrate_profiles(&db.0).unwrap();
        assert_eq!(db.profile(&local.id).unwrap(), local);
        local.thresholds.transaction = 1;
        assert!(db.save(local, None).is_err());
    }

    #[test]
    fn legacy_history_migrates_once_without_losing_entries() {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        let p = db.save(local(), None).unwrap();
        db.0.execute_batch("ALTER TABLE history DROP COLUMN source;")
            .unwrap();
        db.0.execute(
            "INSERT INTO history(id,profile,sql,timestamp,duration_ms,success)
             VALUES(7,?,'SELECT 1/0','2026-01-01T01:02:03Z',12,0)",
            [&p.id],
        )
        .unwrap();
        migrate_history(&db.0).unwrap();
        let sql = "UPDATE orders SET status='paid' WHERE id=1";
        db.record(&p.id, sql, 8, true, HistorySource::DraftDiff)
            .unwrap();
        migrate_history(&db.0).unwrap();
        let rows = db.history(&p.id).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].source, HistorySource::DraftDiff);
        assert_eq!(rows[0].sql, sql);
        assert!(rows[0].success);
        assert_eq!(rows[1].source, HistorySource::Editor);
        assert_eq!(rows[1].id, 7);
        assert_eq!(rows[1].sql, "SELECT 1/0");
        assert_eq!(rows[1].timestamp, "2026-01-01T01:02:03Z");
        assert_eq!(rows[1].duration_ms, 12);
        assert!(!rows[1].success);
    }

    #[test]
    fn history_is_scoped_bounded_and_cascades() {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        let a = db.save(local(), None).unwrap();
        let b = db.save(local(), None).unwrap();
        for i in 0..105 {
            db.record(
                &a.id,
                &format!("SELECT {i}"),
                3,
                true,
                HistorySource::Editor,
            )
            .unwrap();
        }
        db.record(
            &a.id,
            "UPDATE t SET v=1 WHERE id=2",
            4,
            true,
            HistorySource::DraftDiff,
        )
        .unwrap();
        let rows = db.history(&a.id).unwrap();
        assert_eq!(rows.len(), 100);
        assert_eq!(rows[0].source, HistorySource::DraftDiff);
        assert_eq!(rows[1].source, HistorySource::Editor);
        assert_eq!(rows[1].sql, "SELECT 104");
        assert_eq!(rows[99].sql, "SELECT 6");
        assert!(db.history(&b.id).unwrap().is_empty());
        db.delete(&a.id).unwrap();
        assert!(db.history(&a.id).unwrap().is_empty());
    }

    #[test]
    fn history_filters_sensitive_and_oversized_sql_from_both_sources() {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        let p = db.save(local(), None).unwrap();
        for source in [HistorySource::Editor, HistorySource::DraftDiff] {
            db.record(
                &p.id,
                "UPDATE t SET PASSWORD='example' WHERE id=2",
                0,
                true,
                source,
            )
            .unwrap();
            db.record(&p.id, &"x".repeat(64 * 1024 + 1), 0, false, source)
                .unwrap();
        }
        assert!(db.history(&p.id).unwrap().is_empty());
    }

    #[test]
    fn cannot_redirect_saved_password_by_changing_an_endpoint() {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        let mut p = db.save(local(), None).unwrap();
        db.0.execute("UPDATE profiles SET has_password=1", [])
            .unwrap();
        p.host = "another.host".into();
        assert!(db.test_password(&p, None).is_err());
        assert!(db.save(p, None).is_err());
    }
}
