use crate::{
    grants::{Authorization, Grants, WriteAccess},
    transactions::{Review, Ticket, Transactions, REVIEW_TIME},
};
use pg_core::{
    catalog::{self, RelationDetails},
    diff::{self, Edit},
    guard::{check_read_only, statement_commands, statement_ranges, Warning},
    impact::Estimate,
    policy::{Draft, Policy},
    postgres::{self, ErrorLocation, Object, QueryResult, Table},
    thresholds, transaction, Environment, HistoryEntry, HistorySource, Profile, Store,
};
use serde::Serialize;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;
use tauri::State;
use tokio_util::sync::CancellationToken;

pub mod monitoring;

pub struct Desktop {
    store: Mutex<Store>,
    policy: Mutex<Policy>,
    running: Mutex<Option<CancellationToken>>,
    transactions: Transactions,
    monitors: monitoring::Monitors,
    grants: Grants,
}

impl Desktop {
    fn connection(&self, id: &str) -> Result<(Profile, Option<String>), String> {
        let db = self.db()?;
        let profile = db.profile(id)?;
        let password = db.password(&profile)?;
        Ok((profile, password))
    }
    pub fn new(store: Store) -> Self {
        Self {
            store: Mutex::new(store),
            policy: Mutex::default(),
            running: Mutex::default(),
            transactions: Transactions::default(),
            monitors: monitoring::Monitors::default(),
            grants: Grants::default(),
        }
    }
    fn db(&self) -> Result<MutexGuard<'_, Store>, String> {
        self.store
            .lock()
            .map_err(|_| "Local storage unavailable.".into())
    }

    fn record_history(
        &self,
        id: &str,
        sql: &str,
        source: HistorySource,
        start: Instant,
        success: bool,
    ) {
        let duration_ms = start.elapsed().as_millis() as u64;
        // A local history failure must never change the PostgreSQL outcome.
        let _ = self
            .db()
            .and_then(|mut db| db.record(id, sql, duration_ms, success, source));
    }

    fn policy(&self) -> Result<MutexGuard<'_, Policy>, String> {
        self.policy
            .lock()
            .map_err(|_| "Confirmation unavailable.".into())
    }

    fn begin(&self) -> Result<Running<'_>, String> {
        let running = self.reserve()?;
        self.transactions.ensure_idle()?;
        Ok(running)
    }

    fn reserve(&self) -> Result<Running<'_>, String> {
        let mut active = self
            .running
            .lock()
            .map_err(|_| "Query state unavailable.")?;
        if active.is_some() {
            return Err("A query is already running.".into());
        }
        let cancel = CancellationToken::new();
        *active = Some(cancel.clone());
        Ok(Running {
            state: self,
            cancel,
        })
    }
}

struct Running<'a> {
    state: &'a Desktop,
    cancel: CancellationToken,
}
impl Drop for Running<'_> {
    fn drop(&mut self) {
        if let Ok(mut running) = self.state.running.lock() {
            *running = None;
        }
    }
}

#[tauri::command]
pub async fn list_profiles(state: State<'_, Desktop>) -> Result<Vec<Profile>, String> {
    state.db()?.list()
}

#[tauri::command]
pub async fn unlock_writes(
    state: State<'_, Desktop>,
    id: String,
    minutes: u8,
) -> Result<Authorization, String> {
    let _exclusive = state.begin()?;
    let profile = state.db()?.profile(&id)?;
    *state.policy()? = Policy::default();
    state.grants.unlock(&profile, minutes)
}

#[tauri::command]
pub fn write_status(state: State<'_, Desktop>, id: String, grant: String) -> Result<u64, String> {
    state.grants.status(&id, &grant)
}

#[tauri::command]
pub fn lock_writes(state: State<'_, Desktop>, id: String, grant: String) -> Result<(), String> {
    // A late cleanup from the previous view cannot revoke a newer authorization.
    state.grants.revoke(Some((&id, &grant)))
}

/// Offline preview only. Actual execution independently rechecks the saved policy.
#[tauri::command]
pub async fn inspect_sql(sql: String) -> Result<Vec<Warning>, String> {
    if sql.len() > 1024 * 1024 {
        return Err("Enter SQL up to 1 MiB.".into());
    }
    pg_core::guard::inspect(&sql)
}

#[tauri::command]
pub async fn save_profile(
    state: State<'_, Desktop>,
    profile: Profile,
    password: Option<String>,
) -> Result<Profile, String> {
    let _exclusive = state.begin()?;
    *state.policy()? = Policy::default();
    state.grants.revoke(None)?;
    state.db()?.save(profile, password)
}

#[tauri::command]
pub async fn delete_profile(state: State<'_, Desktop>, id: String) -> Result<(), String> {
    let _exclusive = state.begin()?;
    *state.policy()? = Policy::default();
    state.grants.revoke(None)?;
    state.db()?.delete(&id)
}

#[tauri::command]
pub async fn test_profile(
    state: State<'_, Desktop>,
    profile: Profile,
    password: Option<String>,
) -> Result<(), String> {
    let password = state.db()?.test_password(&profile, password)?;
    postgres::test(&profile, password.as_deref()).await
}

#[derive(Serialize)]
pub struct StatementResult {
    command: Option<&'static str>,
    #[serde(flatten)]
    data: QueryResult,
}

#[derive(Serialize)]
pub struct StatementSource {
    statement: usize,
    command: Option<&'static str>,
    sql: String,
}

#[derive(Serialize)]
pub struct ImpactRow {
    statement: usize,
    command: &'static str,
    estimated: Option<u64>,
    actual: Option<u64>,
    partial: bool,
    reason: Option<String>,
}

fn dml(command: &str) -> bool {
    matches!(command, "UPDATE" | "DELETE" | "INSERT" | "MERGE")
}

fn compare_impact(
    projections: Vec<thresholds::Projection>,
    results: &[StatementResult],
) -> Vec<ImpactRow> {
    projections
        .into_iter()
        .filter_map(|row| {
            // Match the original one-based statement number, even when reads
            // and plain EXPLAIN plans are interleaved with the writes.
            let result = results.get(row.statement.checked_sub(1)?)?;
            let command = result.command?;
            Some(ImpactRow {
                statement: row.statement,
                command,
                estimated: row.estimated,
                // Neither a SELECT over a writable CTE nor EXPLAIN ANALYZE
                // reports the underlying writes in its command tag.
                actual: dml(command).then_some(result.data.affected),
                partial: row.partial,
                reason: row.reason,
            })
        })
        .collect()
}

fn locate_failure(
    sql: &str,
    completed: usize,
    commands: &[Option<&'static str>],
    location: ErrorLocation,
) -> Option<(StatementSource, Vec<StatementSource>)> {
    let ranges = statement_ranges(sql);
    if !commands.is_empty() && ranges.len() != commands.len() {
        return None;
    }
    let index = match location {
        ErrorLocation::NextStatement => completed,
        ErrorLocation::Character(position) => {
            // The server can reject a later syntax error before running any SQL.
            // Convert its character offset to a byte offset, including EOF.
            let byte = sql
                .char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(sql.len()))
                .nth(position.checked_sub(1)? as usize)?;
            ranges.iter().position(|range| {
                range.contains(&byte) || (byte == sql.len() && range.end == byte)
            })?
        }
    };
    // Do not blame a completed statement, a later unexecuted command or an
    // implicit commit when a server position and the response stream disagree.
    if completed > 0 && index != completed {
        return None;
    }
    let source = |i: usize, range: &std::ops::Range<usize>| StatementSource {
        statement: i + 1,
        command: commands.get(i).copied().flatten(),
        sql: sql[range.clone()].trim().to_owned(),
    };
    let failed = source(index, ranges.get(index)?);
    // The simple-query request stops on error. Only the completed prefix
    // has server results. A parse error can also skip statements before it.
    let skipped = ranges
        .iter()
        .enumerate()
        .skip(completed)
        .filter(|(i, _)| *i != index)
        .map(|(i, range)| source(i, range))
        .collect();
    Some((failed, skipped))
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum Outcome {
    Complete {
        results: Vec<StatementResult>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        impact: Vec<ImpactRow>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        notices: Vec<Warning>,
        #[serde(skip_serializing_if = "Option::is_none")]
        transaction: Option<Ticket>,
    },
    Failed {
        managed: bool,
        results: Vec<StatementResult>,
        error: String,
        failed: Option<StatementSource>,
        skipped: Vec<StatementSource>,
    },
    Warning {
        warnings: Vec<Warning>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        notices: Vec<Warning>,
        token: String,
        estimates: Vec<Estimate>,
        #[serde(rename = "canTransact")]
        can_transact: bool,
        #[serde(rename = "requiredTransaction")]
        required_transaction: bool,
    },
}

// Sum PostgreSQL's DML completion tags, never the number of displayed rows.
// DDL, modifying CTEs and EXPLAIN ANALYZE may not report the full write count.
fn affected_rows(sql: &str, results: &[StatementResult]) -> (Option<u64>, bool) {
    let mut partial = thresholds::has_unreported_writes(sql);
    let mut total: Option<u64> = None;
    for result in results {
        match result.command.unwrap_or_default() {
            command if dml(command) => {
                total = Some(
                    total
                        .unwrap_or_default()
                        .saturating_add(result.data.affected),
                );
            }
            "SELECT" | "SHOW" | "EXPLAIN" | "TABLE" | "VALUES" => (),
            _ => partial = true,
        }
    }
    // A statement with no count must never mask an already-known overrun.
    (total, partial)
}

#[tauri::command]
pub async fn run_query(
    state: State<'_, Desktop>,
    id: String,
    sql: String,
    token: Option<String>,
    record: bool,
    transaction: Option<bool>,
    grant: Option<String>,
) -> Result<Outcome, String> {
    let task = state.begin()?;
    if sql.trim().is_empty() || sql.len() > 1024 * 1024 || sql.contains('\0') {
        return Err("Enter SQL up to 1 MiB without NUL characters.".into());
    }
    let saved = state.db()?.profile(&id)?;
    let mut profile = saved.clone();
    let mut grant = state.grants.authorize(&mut profile, grant.as_deref())?;
    let mut managed = transaction.unwrap_or(false);
    if grant.is_some() && check_read_only(&sql).is_ok() {
        // Even while unlocked, a single read uses BEGIN READ ONLY and does
        // not consume one operation. Side-effecting functions cannot write.
        profile.read_only = true;
        grant = None;
        managed = false;
    }
    let mut required = profile.environment == Environment::Prod && !profile.read_only;
    managed |= required;
    let (warnings, mut projections) =
        state
            .policy()?
            .check_run(&profile, &sql, token.as_deref(), managed)?;
    let password = state.db()?.password(&profile)?;
    let mut notices = Vec::new();
    if token.is_none() && !profile.read_only && profile.guard {
        let assessment = thresholds::assess(
            &profile,
            password.as_deref(),
            &sql,
            warnings,
            task.cancel.clone(),
        )
        .await;
        if task.cancel.is_cancelled() {
            return Err("Review cancelled. No statements executed.".into());
        }
        if let Some(grant) = &grant {
            grant.check()?;
        }
        required |= assessment.require_transaction;
        managed |= required;
        projections = assessment.projections;
        if !assessment.warnings.is_empty() {
            let can_transact = transaction::supported_batch(&sql);
            if managed && !can_transact {
                return Err(
                    "Transaction review required. Remove transaction controls or unsupported SQL."
                        .into(),
                );
            }
            let token = state
                .policy()?
                .review_run(&profile, &sql, managed, projections);
            return Ok(Outcome::Warning {
                warnings: assessment.warnings,
                notices: assessment.notices,
                token,
                estimates: assessment.estimates,
                can_transact,
                required_transaction: required,
            });
        }
        notices = assessment.notices;
    }
    if managed && !transaction::supported_batch(&sql) {
        return Err("This batch cannot run in a managed transaction. Remove transaction controls or unsupported commands.".into());
    }
    let access = WriteAccess::start(grant)?;
    let start = Instant::now();
    let execution = if managed {
        WriteAccess::run(
            &access,
            &task.cancel,
            transaction::run(&profile, password.as_deref(), &sql, task.cancel.clone()),
        )
        .await
    } else {
        postgres::query_batch(
            &profile,
            password.as_deref(),
            &sql,
            profile.read_only,
            task.cancel.clone(),
        )
        .await
        .map(|batch| (batch, None))
    };
    if record && !task.cancel.is_cancelled() && !matches!(&execution, Ok((_, Some(_)))) {
        let success = execution.as_ref().is_ok_and(|(b, _)| b.error.is_none());
        state.record_history(&id, &sql, HistorySource::Editor, start, success);
    }
    let (batch, pending) = execution?;
    // Even single results need labels to distinguish DML counts from DDL.
    // A parser mismatch must never discard a result or mislabel a statement.
    let mut labels = statement_commands(&sql);
    if labels.len() < batch.results.len()
        || (batch.error.is_none() && labels.len() != batch.results.len())
    {
        labels.clear();
    }
    let completed = batch.results.len();
    let results: Vec<_> = batch
        .results
        .into_iter()
        .enumerate()
        .map(|(index, data)| StatementResult {
            command: labels.get(index).copied().flatten(),
            data,
        })
        .collect();
    Ok(match batch.error {
        Some(error) => {
            let (failed, skipped) = match error
                .location
                .and_then(|location| locate_failure(&sql, completed, &labels, location))
            {
                Some((failed, skipped)) => (Some(failed), skipped),
                None => (None, Vec::new()),
            };
            Outcome::Failed {
                managed,
                results,
                error: error.message,
                failed,
                skipped,
            }
        }
        None => {
            let transaction = if let Some(session) = pending {
                if task.cancel.is_cancelled() {
                    return Err("Query cancelled. The transaction was discarded.".into());
                }
                let (affected, partial) = affected_rows(&sql, &results);
                Some(state.transactions.hold(
                    session,
                    Review {
                        profile: saved,
                        affected,
                        partial,
                        history: record.then_some((sql, HistorySource::Editor)),
                        duration: start.elapsed(),
                        access,
                    },
                    REVIEW_TIME,
                )?)
            } else {
                None
            };
            Outcome::Complete {
                impact: compare_impact(projections, &results),
                results,
                notices,
                transaction,
            }
        }
    })
}

#[tauri::command]
pub fn transaction_status(
    state: State<'_, Desktop>,
    id: String,
    token: String,
) -> Result<u64, String> {
    state.transactions.remaining(&id, &token)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TransactionOutcome {
    Expired,
    RolledBack,
    Committed,
    Rejected(String),
}

#[tauri::command]
pub async fn finish_transaction(
    state: State<'_, Desktop>,
    id: String,
    token: String,
    commit: bool,
    acknowledged_rows: Option<u64>,
) -> Result<TransactionOutcome, String> {
    let _exclusive = state.reserve()?;
    let held = state
        .transactions
        .take(&id, &token, commit, acknowledged_rows)?;
    if held.remaining() == 0 {
        let _ = held.session.finish(false).await;
        return Ok(TransactionOutcome::Expired);
    }
    if !commit {
        held.session.finish(false).await?;
        return Ok(TransactionOutcome::RolledBack);
    }
    // Profile writes are locked while pending. Recheck before the only COMMIT.
    let current = state.db()?.profile(&id)?;
    let locked = if current.environment == Environment::Prod {
        held.review.access.is_none()
    } else {
        current.read_only
    };
    if locked || current != held.review.profile || held.remaining() == 0 {
        let _ = held.session.finish(false).await;
        return Ok(TransactionOutcome::Expired);
    }
    let start = Instant::now();
    let outcome = match held.session.finish(true).await {
        Ok(()) => TransactionOutcome::Committed,
        Err(transaction::FinishError::Rejected(message)) => TransactionOutcome::Rejected(message),
        // History currently has binary outcomes. A lost COMMIT response is
        // neither a known success nor a known failure.
        Err(transaction::FinishError::Unconfirmed(message)) => return Err(message),
    };
    if let Some((sql, source)) = held.review.history {
        let duration_ms = (held.review.duration + start.elapsed()).as_millis() as u64;
        let _ = state.db().and_then(|mut db| {
            db.record(
                &id,
                &sql,
                duration_ms,
                matches!(outcome, TransactionOutcome::Committed),
                source,
            )
        });
    }
    Ok(outcome)
}

#[tauri::command]
pub fn cancel_query(state: State<'_, Desktop>) -> Result<(), String> {
    if let Some(token) = state
        .running
        .lock()
        .map_err(|_| "Query state unavailable.")?
        .as_ref()
    {
        token.cancel();
    }
    Ok(())
}

#[tauri::command]
pub async fn list_objects(state: State<'_, Desktop>, id: String) -> Result<Vec<Object>, String> {
    let (p, password) = state.connection(&id)?;
    tokio::time::timeout(
        std::time::Duration::from_secs(25),
        postgres::schema(&p, password.as_deref()),
    )
    .await
    .map_err(|_| "Schema fetch timed out.")?
}

#[tauri::command]
pub async fn describe_relation(
    state: State<'_, Desktop>,
    id: String,
    table: Table,
) -> Result<RelationDetails, String> {
    let (p, password) = state.connection(&id)?;
    tokio::time::timeout(
        std::time::Duration::from_secs(25),
        catalog::describe(&p, password.as_deref(), &table),
    )
    .await
    .map_err(|_| "Loading the object structure timed out.")?
}

#[tauri::command]
pub async fn browse_table(
    state: State<'_, Desktop>,
    id: String,
    table: Table,
    index: bool,
) -> Result<QueryResult, String> {
    let task = state.begin()?;
    let (p, password) = state.connection(&id)?;
    if index {
        postgres::index(&p, password.as_deref(), &table, task.cancel.clone()).await
    } else {
        postgres::browse(&p, password.as_deref(), &table, task.cancel.clone()).await
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    sql: String,
    token: String,
    rows: u64,
    required_transaction: bool,
}

#[tauri::command]
pub async fn preview_diff(
    state: State<'_, Desktop>,
    id: String,
    table: Table,
    primary_key: Vec<String>,
    edits: Vec<Edit>,
    grant: Option<String>,
) -> Result<Preview, String> {
    let _exclusive = state.begin()?;
    let mut profile = state.db()?.profile(&id)?;
    state.grants.authorize(&mut profile, grant.as_deref())?;
    let rows = diff::row_count(&primary_key, &edits)?;
    let (sql, token) = state.policy()?.preview(
        &profile,
        Draft {
            table,
            primary_key,
            edits,
        },
    )?;
    Ok(Preview {
        sql,
        token,
        rows,
        required_transaction: diff::requires_review(&profile, rows),
    })
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum DiffResult {
    Committed(u64),
    Pending { affected: u64, transaction: Ticket },
}

#[tauri::command]
pub async fn apply_diff(
    state: State<'_, Desktop>,
    id: String,
    token: String,
    record: bool,
    grant: Option<String>,
) -> Result<DiffResult, String> {
    let task = state.begin()?;
    let saved = state.db()?.profile(&id)?;
    let mut p = saved.clone();
    let grant = state.grants.authorize(&mut p, grant.as_deref())?;
    let (draft, sql) = state.policy()?.confirm(&p, &token)?;
    let password = state.db()?.password(&p)?;
    let rows = diff::row_count(&draft.primary_key, &draft.edits)?;
    let start = Instant::now();
    if diff::requires_review(&p, rows) {
        let access = WriteAccess::start(grant)?;
        let staged = WriteAccess::run(
            &access,
            &task.cancel,
            diff::stage(
                &p,
                password.as_deref(),
                &draft.table,
                &draft.primary_key,
                &draft.edits,
                task.cancel.clone(),
            ),
        )
        .await;
        if task.cancel.is_cancelled() {
            return Err("Draft cancelled. Transaction discarded.".into());
        }
        if record && staged.is_err() {
            state.record_history(&id, &sql, HistorySource::DraftDiff, start, false);
        }
        let (affected, session) = staged?;
        let transaction = state.transactions.hold(
            session,
            Review {
                profile: saved,
                affected: Some(affected),
                partial: false,
                history: record.then_some((sql, HistorySource::DraftDiff)),
                duration: start.elapsed(),
                access,
            },
            REVIEW_TIME,
        )?;
        return Ok(DiffResult::Pending {
            affected,
            transaction,
        });
    }
    let result = diff::apply(
        &p,
        password.as_deref(),
        &draft.table,
        &draft.primary_key,
        &draft.edits,
    )
    .await;
    if record {
        state.record_history(&id, &sql, HistorySource::DraftDiff, start, result.is_ok());
    }
    result.map(DiffResult::Committed)
}

#[tauri::command]
pub async fn query_history(
    state: State<'_, Desktop>,
    id: String,
) -> Result<Vec<HistoryEntry>, String> {
    state.db()?.history(&id)
}

#[tauri::command]
pub async fn clear_history(state: State<'_, Desktop>, id: String) -> Result<(), String> {
    state.db()?.clear_history(&id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_matches_the_write_tag_not_displayed_rows_or_plan_results() {
        let result = |command, affected| StatementResult {
            command,
            data: QueryResult {
                affected,
                truncated: true,
                ..Default::default()
            },
        };
        let projected = |statement, estimated, partial| thresholds::Projection {
            statement,
            estimated,
            partial,
            reason: None,
        };
        let rows = compare_impact(
            vec![
                projected(2, Some(1), false),
                projected(4, Some(12), true),
                projected(5, None, false),
                projected(6, Some(10), false),
                projected(7, Some(2), false),
            ],
            &[
                result(Some("SELECT"), 3),
                result(Some("UPDATE"), 6_000),
                result(Some("EXPLAIN"), 8),
                result(Some("SELECT"), 7),
                result(Some("DELETE"), 0),
                result(Some("TRUNCATE"), 0),
                result(None, 2),
            ],
        );
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].statement, 2);
        assert_eq!(rows[0].actual, Some(6_000));
        assert_eq!(rows[1].estimated, Some(12));
        assert!(rows[1].partial);
        assert_eq!(rows[1].actual, None);
        assert_eq!(rows[2].estimated, None);
        assert_eq!(rows[2].actual, Some(0));
        assert_eq!(rows[3].actual, None);
    }
}
