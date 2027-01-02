//! A reviewed batch owns one private PostgreSQL session until the user decides.
//! Dropping it never sends COMMIT. PostgreSQL aborts the transaction on disconnect.
use crate::{
    activity::Identity,
    guard::{parse_for_audit, statement_ranges},
    postgres::{collect, connect, db_error, BatchError, BatchResult, ErrorLocation, Session},
    Profile,
};
use sqlparser::ast::{ObjectType, Statement};
use std::{future::Future, ops::Range, time::Duration};
use tokio::time::timeout;
use tokio_postgres::{error::SqlState, Client};
use tokio_util::sync::CancellationToken;

pub struct Transaction {
    session: Session,
    identity: Option<Identity>,
}

#[derive(Debug)]
pub enum FinishError {
    Rejected(String),
    Unconfirmed(String),
}

impl From<FinishError> for String {
    fn from(error: FinishError) -> Self {
        match error {
            FinishError::Rejected(message) | FinishError::Unconfirmed(message) => message,
        }
    }
}

fn supported(statement: &Statement) -> bool {
    match statement {
        Statement::Query(_)
        | Statement::Insert(_)
        | Statement::Update { .. }
        | Statement::Delete(_)
        | Statement::Merge { .. }
        | Statement::ShowVariable { .. }
        | Statement::AlterTable { .. }
        | Statement::Truncate { .. }
        | Statement::Drop {
            object_type: ObjectType::Table | ObjectType::Index | ObjectType::View,
            ..
        } => true,
        Statement::Explain { statement, .. } => supported(statement),
        _ => false,
    }
}

// Reject unknown syntax, user transaction control, session settings and routines
// that can end a transaction. Never fall back to auto-commit for an invalid batch.
fn checked_ranges(sql: &str) -> Option<Vec<Range<usize>>> {
    let parsed = parse_for_audit(sql)?;
    if parsed.is_empty() || !parsed.iter().all(supported) {
        return None;
    }
    let ranges = statement_ranges(sql);
    (ranges.len() == parsed.len()).then_some(ranges)
}

pub fn supported_batch(sql: &str) -> bool {
    checked_ranges(sql).is_some()
}

async fn execute(
    client: &Client,
    sql: &str,
    ranges: Vec<Range<usize>>,
) -> Result<BatchResult, String> {
    for range in &ranges {
        // Extended Parse rejects a second command hidden in a locally parsed
        // statement. Never execute split or AST-reformatted SQL.
        if let Err(err) = client.prepare(&sql[range.clone()]).await {
            // No statement has run yet. PostgreSQL's error position belongs
            // to this fragment, not to the batch displayed by the editor.
            let mut error = BatchError::from(err);
            if error.location.is_none() {
                return Err(error.message);
            }
            error.location = Some(ErrorLocation::Character(
                sql[..range.start].chars().count() as u32 + 1,
            ));
            return Ok(BatchResult {
                results: Vec::new(),
                error: Some(error),
            });
        }
    }
    let batch = collect(client, sql).await?;
    if batch.error.is_none() {
        client
            .batch_execute("RELEASE SAVEPOINT pg_guard_batch")
            .await
            .map_err(db_error)?;
        if batch.results.len() != ranges.len() {
            return Err("Unexpected statement boundaries. Transaction discarded.".into());
        }
    }
    Ok(batch)
}

/// The caller must first authorize the exact SQL against the saved guard policy.
pub async fn run(
    profile: &Profile,
    password: Option<&str>,
    sql: &str,
    cancel: CancellationToken,
) -> Result<(BatchResult, Option<Transaction>), String> {
    let ranges = checked_ranges(sql).ok_or(
        "Cannot run this SQL in a managed transaction. Remove transaction controls or unsupported commands.",
    )?;
    let transaction = Transaction::begin(profile, password, &cancel).await?;
    let result = transaction
        .cancellable(&cancel, execute(transaction.client(), sql, ranges))
        .await;
    match result {
        Ok(batch) if batch.error.is_none() && !cancel.is_cancelled() => {
            Ok((batch, Some(transaction)))
        }
        other => {
            // Preserve the original SQL error and any preceding results.
            let _ = transaction.finish(false).await;
            if cancel.is_cancelled() {
                return Err("Query cancelled. The transaction was discarded.".into());
            }
            Ok((other?, None))
        }
    }
}

impl Transaction {
    /// Both the editor and Draft Diff keep the same private session until review.
    pub(crate) async fn begin(
        profile: &Profile,
        password: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Self, String> {
        if profile.read_only {
            return Err("Read-only mode does not allow a managed write transaction.".into());
        }
        let session = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("Query cancelled before execution.".into()),
            result = connect(profile, password) => result?,
        };
        let mut tx = Self {
            session,
            identity: None,
        };
        // Keep stricter server limits. The idle timeout backs up the local
        // deadline if the UI or network disappears while a decision is pending.
        let begin = tx.client().batch_execute(
            "BEGIN;
             SELECT pg_catalog.set_config(name, LEAST(NULLIF(setting::bigint, 0), cap)::text, true)
             FROM pg_catalog.pg_settings
             JOIN (VALUES ('idle_in_transaction_session_timeout', 125000), ('lock_timeout', 5000))
               AS limits(name, cap) USING (name);
             SAVEPOINT pg_guard_batch",
        );
        tx.cancellable(cancel, async { begin.await.map_err(db_error) })
            .await?;
        // Capture identity inside BEGIN for transaction poolers. Never query the
        // held connection during review, which would reset the server idle timer.
        tx.identity = tx
            .cancellable(cancel, async {
                match Identity::capture(tx.client()).await {
                    Ok(id) => Ok(Some(id)),
                    // Restricted monitoring must not prevent normal review.
                    Err(err) if err.code() == Some(&SqlState::INSUFFICIENT_PRIVILEGE) => {
                        tx.client()
                            .batch_execute("ROLLBACK TO SAVEPOINT pg_guard_batch")
                            .await
                            .map_err(db_error)?;
                        Ok(None)
                    }
                    Err(err) => Err(db_error(err)),
                }
            })
            .await?;
        Ok(tx)
    }

    pub fn identity(&self) -> Option<Identity> {
        self.identity
    }

    pub(crate) fn client(&self) -> &Client {
        &self.session.client
    }

    pub(crate) async fn cancellable<T>(
        &self,
        cancel: &CancellationToken,
        operation: impl Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                self.session.cancel().await;
                Err("Query cancelled. The transaction was discarded.".into())
            }
            result = operation => result,
        }
    }

    pub fn is_closed(&self) -> bool {
        self.session.client.is_closed()
    }

    pub async fn finish(self, commit: bool) -> Result<(), FinishError> {
        let command = if commit { "COMMIT" } else { "ROLLBACK" };
        timeout(
            Duration::from_secs(10),
            self.session.client.batch_execute(command),
        )
        .await
        .map_err(|_| FinishError::Unconfirmed(format!("{command} timed out.")))?
        .map_err(|err| {
            // Never advise retrying an ambiguous COMMIT. Even an error packet
            // can signal a lost connection or an unknown completion outcome.
            if err.as_db_error().is_some_and(|db| {
                db.parsed_severity() == Some(tokio_postgres::error::Severity::Error)
                    && !db.code().code().starts_with("08")
                    && db.code().code() != "40003"
            }) {
                FinishError::Rejected(db_error(err))
            } else {
                FinishError::Unconfirmed(db_error(err))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_sql_that_could_end_or_replace_the_managed_transaction() {
        for sql in [
            "",
            "BEGIN; SELECT 1; COMMIT",
            "SELECT 1; END; DELETE FROM t",
            "SELECT 1; ROLLBACK; SELECT 2",
            "ABORT",
            "COMMIT AND CHAIN",
            "UPDATE t SET x=1; END WORK AND CHAIN; SELECT 1",
            "UPDATE t SET x=1; RELEASE SAVEPOINT pg_guard_batch",
            "ROLLBACK TO SAVEPOINT pg_guard_batch",
            "EXPLAIN COMMIT",
            "PREPARE TRANSACTION 'x'",
            "SAVEPOINT escape",
            "DO $$ BEGIN COMMIT; END $$",
            "CALL p()",
            "EXECUTE p",
            "SET LOCAL statement_timeout = 0",
            "COPY t FROM STDIN",
            "VACUUM",
            "DROP DATABASE db",
            "UPDATE t SET x=2 WHERE",
            "DELETE FROM t; /* ; */ COMMIT; --",
        ] {
            assert!(!supported_batch(sql), "{sql}");
        }
    }

    #[test]
    fn supports_reviewed_dml_and_transactional_ddl() {
        for sql in [
            "SELECT 'COMMIT;'; UPDATE ONLY t SET x=2 RETURNING *; SELECT 2",
            "TRUNCATE t; DROP TABLE t;",
            "WITH q AS (SELECT 1) DELETE FROM t",
            "EXPLAIN DELETE FROM t",
            "SELECT $$;ROLLBACK;$$",
            "ALTER TABLE t DROP COLUMN a",
        ] {
            assert!(supported_batch(sql), "{sql}");
        }
    }
}
