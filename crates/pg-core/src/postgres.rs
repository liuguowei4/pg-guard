//! A fresh session per operation keeps cancellation, GUCs and transactions isolated.
use std::{future::ready, mem::size_of, time::Duration};

use futures_util::TryStreamExt;
use native_tls::TlsConnector;
use postgres_native_tls::MakeTlsConnector;
use serde::{Deserialize, Serialize};
use tokio::{task::JoinHandle, time::timeout};
use tokio_postgres::{
    config::SslMode,
    error::{ErrorPosition, Severity, SqlState},
    Client, Config, SimpleQueryMessage,
};
use tokio_util::sync::CancellationToken;

use crate::Profile;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ROWS: usize = 5_000;
const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Object {
    pub schema: String,
    pub name: String,
    pub kind: String,
    pub parent: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    pub schema: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Editable {
    pub table: Table,
    pub primary_key: Vec<String>,
    pub writable: Vec<String>,
}

#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub affected: u64,
    pub truncated: bool,
    pub editable: Option<Editable>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchResult {
    /// In server completion order. Completion does not imply a transaction committed.
    pub results: Vec<QueryResult>,
    /// A later failure invalidates the batch even if earlier commands completed.
    pub error: Option<BatchError>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BatchError {
    pub message: String,
    pub location: Option<ErrorLocation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ErrorLocation {
    /// PostgreSQL reports a one-based character position in the original query.
    Character(u32),
    /// The server failed while executing the next command in the stream.
    NextStatement,
}

impl From<tokio_postgres::Error> for BatchError {
    fn from(err: tokio_postgres::Error) -> Self {
        // A disconnect or cancellation does not identify a failed statement.
        // An internal position points into a function, not the editor buffer.
        let location = err.as_db_error().and_then(|db| {
            if db.parsed_severity() != Some(Severity::Error)
                || db.code() == &SqlState::QUERY_CANCELED
            {
                return None;
            }
            match db.position() {
                Some(ErrorPosition::Original(p)) => Some(ErrorLocation::Character(*p)),
                // PostgreSQL can reject the syntax of the entire buffer before
                // completing any command. Don't attribute that to statement 1.
                _ if db.code() == &SqlState::SYNTAX_ERROR => None,
                _ => Some(ErrorLocation::NextStatement),
            }
        });
        Self {
            message: db_error(err),
            location,
        }
    }
}

impl BatchResult {
    // Keep the existing single-result API for callers outside the editor.
    fn into_result(self) -> Result<QueryResult, String> {
        if let Some(error) = self.error {
            return Err(error.message);
        }
        let mut result = QueryResult::default();
        for next in self.results {
            let affected = result.affected.saturating_add(next.affected);
            if result.columns.is_empty() || !next.columns.is_empty() {
                result = next;
            }
            result.affected = affected;
        }
        Ok(result)
    }
}

pub(crate) fn ident(name: &str) -> Result<String, String> {
    // PostgreSQL can silently truncate longer names to a different object.
    if name.is_empty() || name.len() > 63 || name.contains('\0') {
        return Err("Invalid PostgreSQL identifier".into());
    }
    Ok(format!("\"{}\"", name.replace('"', "\"\"")))
}

impl Table {
    pub(crate) fn qualified(&self) -> Result<String, String> {
        Ok(format!("{}.{}", ident(&self.schema)?, ident(&self.name)?))
    }
}

pub(crate) fn db_error(err: tokio_postgres::Error) -> String {
    match err.as_db_error() {
        Some(db) => format!("{}: {}", db.code().code(), db.message()),
        None => err.to_string(),
    }
}

pub(crate) struct Session {
    pub(crate) client: Client,
    tls: MakeTlsConnector,
    driver: JoinHandle<()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // A lost cancel request must not leave a detached driver draining rows.
        self.driver.abort();
    }
}

impl Session {
    pub(crate) async fn cancel(&self) {
        let token = self.client.cancel_token();
        let _ = timeout(Duration::from_secs(4), token.cancel_query(self.tls.clone())).await;
    }
}

pub(crate) async fn connect(profile: &Profile, password: Option<&str>) -> Result<Session, String> {
    let tls =
        MakeTlsConnector::new(TlsConnector::new().map_err(|_| "Could not initialize system TLS")?);
    let mut config = Config::new();
    config
        .host(&profile.host)
        .port(profile.port)
        .user(&profile.user)
        .dbname(&profile.database)
        .application_name("PG Guard")
        .options("-c standard_conforming_strings=on")
        .ssl_mode(if profile.tls {
            SslMode::Require
        } else {
            SslMode::Disable
        });
    if let Some(password) = password {
        config.password(password);
    }
    let (client, connection) = timeout(CONNECT_TIMEOUT, config.connect(tls.clone()))
        .await
        .map_err(|_| "Connection timed out")?
        .map_err(db_error)?;
    let driver = tokio::spawn(async move {
        // The client side reports errors. Never log connection data.
        let _ = connection.await;
    });
    Ok(Session {
        client,
        tls,
        driver,
    })
}

pub async fn test(profile: &Profile, password: Option<&str>) -> Result<(), String> {
    let session = connect(profile, password).await?;
    timeout(CONNECT_TIMEOUT, session.client.batch_execute("SELECT 1"))
        .await
        .map_err(|_| "Connection test timed out")?
        .map_err(db_error)
}

pub async fn schema(profile: &Profile, password: Option<&str>) -> Result<Vec<Object>, String> {
    let session = connect(profile, password).await?;
    let rows = session
        .client
        .query(
            "SELECT ns.nspname::text, c.relname::text,
                CASE WHEN c.relkind IN ('v','m') THEN 'view'
                     WHEN c.relkind IN ('i','I') THEN 'index' ELSE 'table' END,
                parent.relname::text
           FROM pg_catalog.pg_class c
           JOIN pg_catalog.pg_namespace ns ON ns.oid = c.relnamespace
           LEFT JOIN pg_catalog.pg_index idx ON idx.indexrelid = c.oid
           LEFT JOIN pg_catalog.pg_class parent ON parent.oid = idx.indrelid
          WHERE c.relkind IN ('r','p','f','v','m','i','I')
            AND ns.nspname <> 'information_schema' AND ns.nspname !~ '^pg_'
            AND pg_catalog.has_schema_privilege(ns.oid, 'USAGE')
          ORDER BY 1, 3, 2",
            &[],
        )
        .await
        .map_err(db_error)?;
    Ok(rows
        .into_iter()
        .map(|row| Object {
            schema: row.get(0),
            name: row.get(1),
            kind: row.get(2),
            parent: row.get(3),
        })
        .collect())
}

/// Called under a relation lock, both after browsing and before writing.
pub(crate) async fn editable(client: &Client, table: &Table) -> Result<Option<Editable>, String> {
    let rows = client
        .query(
            "SELECT a.attname::text,
                a.attgenerated = '' AND a.attidentity = ''
                  AND has_column_privilege(c.oid, a.attnum, 'UPDATE'),
                EXISTS (SELECT 1
                          FROM pg_index i, unnest(i.indkey) WITH ORDINALITY k(num, pos)
                         WHERE i.indrelid = c.oid AND i.indisprimary AND i.indisvalid
                           AND k.pos <= i.indnkeyatts AND k.num = a.attnum)
           FROM pg_class c
           JOIN pg_namespace ns ON ns.oid = c.relnamespace
           JOIN pg_attribute a ON a.attrelid = c.oid
          WHERE ns.nspname = $1 AND c.relname = $2
            AND c.relkind = 'r' AND NOT c.relhassubclass
            AND ns.nspname <> 'information_schema' AND ns.nspname !~ '^pg_'
            AND a.attnum > 0 AND NOT a.attisdropped
          ORDER BY a.attnum",
            &[&table.schema, &table.name],
        )
        .await
        .map_err(db_error)?;
    let mut primary_key = Vec::new();
    let mut writable = Vec::new();
    for row in rows {
        if row.get::<_, bool>(2) {
            primary_key.push(row.get(0));
        } else if row.get::<_, bool>(1) {
            writable.push(row.get(0));
        }
    }
    if primary_key.is_empty() || writable.is_empty() {
        return Ok(None);
    }
    Ok(Some(Editable {
        table: table.clone(),
        primary_key,
        writable,
    }))
}

#[derive(Default)]
struct Collector {
    results: Vec<QueryResult>,
    current: QueryResult,
    stored_bytes: usize,
}

impl Collector {
    fn receive(&mut self, message: SimpleQueryMessage) -> Result<(), tokio_postgres::Error> {
        match message {
            SimpleQueryMessage::RowDescription(columns) => {
                self.describe(columns.iter().map(|column| column.name()));
            }
            SimpleQueryMessage::Row(row) => {
                self.row((0..row.len()).map(|i| row.try_get(i)))?;
            }
            SimpleQueryMessage::CommandComplete(count) => {
                self.current.affected = count;
                self.results.push(std::mem::take(&mut self.current));
            }
            _ => {}
        }
        Ok(())
    }

    fn describe<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) {
        for name in names {
            let bytes = self.stored_bytes + size_of::<String>() + name.len();
            // Preserve a grid header even when earlier results exhausted the budget.
            if bytes > MAX_BYTES && !self.current.columns.is_empty() {
                self.current.truncated = true;
                break;
            }
            self.stored_bytes = bytes;
            self.current.columns.push(name.to_owned());
        }
    }

    fn row<'a>(
        &mut self,
        row: impl ExactSizeIterator<Item = Result<Option<&'a str>, tokio_postgres::Error>>,
    ) -> Result<(), tokio_postgres::Error> {
        // Charge only complete rows, leaving space for later small result sets.
        let mut bytes = self.stored_bytes
            + size_of::<Vec<Option<String>>>()
            + row.len() * size_of::<Option<String>>();
        if self.current.truncated || self.current.rows.len() >= MAX_ROWS || bytes > MAX_BYTES {
            self.current.truncated = true;
            return Ok(());
        }
        let mut cells = Vec::with_capacity(row.len());
        for value in row {
            let value = value?;
            bytes += value.map_or(0, str::len);
            if bytes > MAX_BYTES {
                self.current.truncated = true;
                return Ok(());
            }
            cells.push(value.map(str::to_owned));
        }
        self.stored_bytes = bytes;
        self.current.rows.push(cells);
        Ok(())
    }

    fn finish(self, error: Option<BatchError>) -> Result<BatchResult, String> {
        if self.results.is_empty() {
            if let Some(BatchError {
                message,
                location: None,
            }) = error
            {
                return Err(message);
            }
        }
        Ok(BatchResult {
            results: self.results,
            error,
        })
    }
}

/// Keep a single simple-query request so PostgreSQL controls statement boundaries
/// and transactions. Drain past display limits to observe errors and COMMITs.
pub(crate) async fn collect(client: &Client, sql: &str) -> Result<BatchResult, String> {
    let stream = client.simple_query_raw(sql).await.map_err(db_error)?;
    let mut collector = Collector::default();
    let error = stream
        .try_for_each(|message| ready(collector.receive(message)))
        .await
        .err()
        .map(BatchError::from);
    collector.finish(error)
}

enum Source<'a> {
    Editor { sql: &'a str, read_only: bool },
    Table(&'a Table),
    Index(&'a Table),
}

async fn execute(client: &Client, source: Source<'_>) -> Result<BatchResult, String> {
    if let Source::Editor {
        sql,
        read_only: false,
    } = source
    {
        return collect(client, sql).await;
    }
    client
        .batch_execute("BEGIN READ ONLY; SELECT 1")
        .await
        .map_err(db_error)?;
    let result = match source {
        Source::Editor { sql, .. } => {
            // PostgreSQL's extended Parse independently rejects multi-statement
            // input, including attempts to end the read-only transaction early.
            client.prepare(sql).await.map_err(db_error)?;
            collect(client, sql).await?
        }
        Source::Index(index) => {
            let rows = client
                .query(
                    "SELECT schemaname::text, tablename::text, indexname::text, indexdef
                 FROM pg_catalog.pg_indexes WHERE schemaname = $1 AND indexname = $2",
                    &[&index.schema, &index.name],
                )
                .await
                .map_err(db_error)?;
            let result = QueryResult {
                columns: ["schema", "table", "index", "definition"]
                    .map(String::from)
                    .to_vec(),
                rows: rows
                    .into_iter()
                    .map(|row| (0..4).map(|i| row.get(i)).collect())
                    .collect(),
                ..Default::default()
            };
            BatchResult {
                results: vec![result],
                error: None,
            }
        }
        Source::Table(table) => {
            client
                .batch_execute("SET LOCAL search_path = pg_catalog")
                .await
                .map_err(db_error)?;
            let sql = format!(
                "SELECT * FROM {} LIMIT {}",
                table.qualified()?,
                MAX_ROWS + 1
            );
            let mut batch = collect(client, &sql).await?;
            if let Some(grid) = batch.results.first_mut() {
                grid.editable = editable(client, table).await?;
            }
            batch
        }
    };
    client.batch_execute("ROLLBACK").await.map_err(db_error)?;
    Ok(result)
}

async fn run(
    profile: &Profile,
    password: Option<&str>,
    source: Source<'_>,
    cancel: CancellationToken,
) -> Result<BatchResult, String> {
    let session = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err("Query cancelled before execution".into()),
        connected = connect(profile, password) => connected?,
    };
    if cancel.is_cancelled() {
        return Err("Query cancelled before execution".into());
    }
    let pending = execute(&session.client, source);
    tokio::pin!(pending);
    tokio::select! {
        biased;
        result = &mut pending => result,
        _ = cancel.cancelled() => {
            let token = session.client.cancel_token();
            // Cancelling races with completion. Report the server's actual
            // result when possible, and never assume a write was rolled back.
            timeout(Duration::from_secs(4), async {
                let _ = token.cancel_query(session.tls.clone()).await;
                pending.await
            }).await.map_err(|_| "Cancellation unconfirmed. Verify the database before retrying.")?
        }
    }
}

/// The caller enforces the saved profile's policy before passing editor SQL.
pub async fn query_batch(
    profile: &Profile,
    password: Option<&str>,
    sql: &str,
    read_only: bool,
    cancel: CancellationToken,
) -> Result<BatchResult, String> {
    run(profile, password, Source::Editor { sql, read_only }, cancel).await
}

/// Compatibility view of a batch: the last row set and combined command count.
pub async fn query(
    profile: &Profile,
    password: Option<&str>,
    sql: &str,
    read_only: bool,
    cancel: CancellationToken,
) -> Result<QueryResult, String> {
    query_batch(profile, password, sql, read_only, cancel)
        .await?
        .into_result()
}

pub async fn browse(
    profile: &Profile,
    password: Option<&str>,
    table: &Table,
    cancel: CancellationToken,
) -> Result<QueryResult, String> {
    run(profile, password, Source::Table(table), cancel)
        .await?
        .into_result()
}

pub async fn index(
    profile: &Profile,
    password: Option<&str>,
    index: &Table,
    cancel: CancellationToken,
) -> Result<QueryResult, String> {
    run(profile, password, Source::Index(index), cancel)
        .await?
        .into_result()
}

#[cfg(test)]
mod tests {
    use super::*;
    use SimpleQueryMessage::CommandComplete;

    #[test]
    fn each_command_owns_its_count_columns_and_rows() {
        let mut batch = Collector::default();
        batch.receive(CommandComplete(0)).unwrap();
        batch.receive(CommandComplete(3)).unwrap();
        batch.describe(["id"]);
        batch.receive(CommandComplete(0)).unwrap();
        batch.describe(["txt", "empty"]);
        batch.row([Ok(Some("a;b")), Ok(None)].into_iter()).unwrap();
        batch.receive(CommandComplete(1)).unwrap();
        batch.receive(CommandComplete(2)).unwrap();

        let batch = batch.finish(None).unwrap();
        assert!(batch.error.is_none());
        let rows = &batch.results;
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].affected, 0);
        assert_eq!(rows[1].affected, 3);
        assert_eq!(rows[2].columns, ["id"]);
        assert!(rows[2].rows.is_empty());
        assert_eq!(rows[3].columns, ["txt", "empty"]);
        assert_eq!(rows[3].rows[0], [Some("a;b".into()), None]);
        assert!(rows[4].columns.is_empty() && rows[4].rows.is_empty());
        assert_eq!(rows[4].affected, 2);
        let legacy = batch.into_result().unwrap();
        assert_eq!(legacy.affected, 6);
        assert_eq!(legacy.columns, ["txt", "empty"]);
    }

    #[test]
    fn failed_statement_cannot_publish_partial_rows() {
        let failure = Some(BatchError {
            message: "22012: division by zero".into(),
            location: Some(ErrorLocation::NextStatement),
        });
        let first = Collector::default().finish(failure.clone()).unwrap();
        assert!(first.results.is_empty());
        assert_eq!(first.error, failure);
        assert!(Collector::default()
            .finish(Some(BatchError {
                message: "disconnected".into(),
                location: None,
            }))
            .is_err());
        let mut batch = Collector::default();
        batch.receive(CommandComplete(4)).unwrap();
        batch.describe(["partial"]);
        batch.row([Ok(Some("1"))].into_iter()).unwrap();
        let batch = batch.finish(failure.clone()).unwrap();
        assert_eq!(batch.results.len(), 1);
        assert_eq!(batch.results[0].affected, 4);
        assert_eq!(batch.error, failure);
        assert_eq!(batch.into_result().err(), failure.map(|e| e.message));
    }

    #[test]
    fn row_limit_resets_but_byte_budget_is_shared() {
        let mut batch = Collector::default();
        batch.describe(["n"]);
        for _ in 0..=MAX_ROWS {
            batch.row([Ok(None)].into_iter()).unwrap();
        }
        let used = batch.stored_bytes;
        batch.receive(CommandComplete(MAX_ROWS as u64 + 1)).unwrap();
        batch.describe(["n"]);
        let large = "x".repeat(MAX_BYTES - used);
        batch.row([Ok(Some(large.as_str()))].into_iter()).unwrap();
        batch.receive(CommandComplete(1)).unwrap();
        batch.describe(["ok"]);
        batch.row([Ok(Some("ok"))].into_iter()).unwrap();
        batch.receive(CommandComplete(1)).unwrap();
        let results = batch.finish(None).unwrap().results;
        assert_eq!(results[0].rows.len(), MAX_ROWS);
        assert_eq!(results[0].affected, MAX_ROWS as u64 + 1);
        assert!(results[0].truncated);
        assert!(results[1].truncated && results[1].rows.is_empty());
        assert_eq!(results[2].rows[0], [Some("ok".into())]);
        assert!(!results[2].truncated);
    }

    #[test]
    fn quotes_each_component_as_one_identifier() {
        let table = Table {
            schema: "a.b".into(),
            name: "x\"; DELETE FROM t;--".into(),
        };
        assert_eq!(
            table.qualified().unwrap(),
            "\"a.b\".\"x\"\"; DELETE FROM t;--\""
        );
        assert!(ident("").is_err());
        assert!(ident("ok\0bad").is_err());
        assert!(ident(&"表".repeat(22)).is_err());
    }
}
