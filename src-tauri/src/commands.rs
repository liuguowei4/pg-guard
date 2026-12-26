use pg_core::{
    catalog::{self, RelationDetails},
    diff::{self, Edit},
    guard::{statement_commands, statement_ranges, Warning},
    policy::{Draft, Policy},
    postgres::{self, ErrorLocation, Object, QueryResult, Table},
    HistoryEntry, HistorySource, Profile, Store,
};
use serde::Serialize;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;
use tauri::State;
use tokio_util::sync::CancellationToken;

pub struct Desktop {
    store: Mutex<Store>,
    policy: Mutex<Policy>,
    running: Mutex<Option<CancellationToken>>,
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
    state.db()?.save(profile, password)
}

#[tauri::command]
pub async fn delete_profile(state: State<'_, Desktop>, id: String) -> Result<(), String> {
    let _exclusive = state.begin()?;
    *state.policy()? = Policy::default();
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
    },
    Failed {
        results: Vec<StatementResult>,
        error: String,
        failed: Option<StatementSource>,
        skipped: Vec<StatementSource>,
    },
    Warning {
        warnings: Vec<Warning>,
        token: String,
    },
}

#[tauri::command]
pub async fn run_query(
    state: State<'_, Desktop>,
    id: String,
    sql: String,
    token: Option<String>,
    record: bool,
) -> Result<Outcome, String> {
    let task = state.begin()?;
    let profile = state.db()?.profile(&id)?;
    if let Some((warnings, token)) = state
        .policy()?
        .authorize(&profile, &sql, token.as_deref())?
    {
        return Ok(Outcome::Warning { warnings, token });
    }
    let password = state.db()?.password(&profile)?;
    let start = Instant::now();
    let batch = postgres::query_batch(
        &profile,
        password.as_deref(),
        &sql,
        profile.read_only,
        task.cancel.clone(),
    )
    .await;
    if record && !task.cancel.is_cancelled() {
        let success = batch.as_ref().is_ok_and(|b| b.error.is_none());
        state.record_history(&id, &sql, HistorySource::Editor, start, success);
    }
    let batch = batch?;
    // Only multi-statement runs need labels. A parser mismatch must never
    // discard a server result or attach a command to the wrong statement.
    let mut labels = Vec::new();
    if batch.results.len() > 1 || batch.error.is_some() {
        let commands = statement_commands(&sql);
        if commands.len() == batch.results.len()
            || (batch.error.is_some() && commands.len() > batch.results.len())
        {
            labels = commands;
        }
    }
    let completed = batch.results.len();
    let results = batch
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
                results,
                error: error.message,
                failed,
                skipped,
            }
        }
        None => Outcome::Complete { results },
    })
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
pub struct Preview {
    sql: String,
    token: String,
}

#[tauri::command]
pub async fn preview_diff(
    state: State<'_, Desktop>,
    id: String,
    table: Table,
    primary_key: Vec<String>,
    edits: Vec<Edit>,
) -> Result<Preview, String> {
    let profile = state.db()?.profile(&id)?;
    let (sql, token) = state.policy()?.preview(
        &profile,
        Draft {
            table,
            primary_key,
            edits,
        },
    )?;
    Ok(Preview { sql, token })
}

#[tauri::command]
pub async fn apply_diff(
    state: State<'_, Desktop>,
    id: String,
    token: String,
    record: bool,
) -> Result<u64, String> {
    let _exclusive = state.begin()?;
    let (p, password) = state.connection(&id)?;
    let (draft, sql) = state.policy()?.confirm(&p, &token)?;
    let start = Instant::now();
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
    result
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
