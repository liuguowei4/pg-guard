//! Observations use fixed read-only queries, separate from the editor's
//! cancellable work and from the session holding a transaction for review.
use super::Desktop;
use pg_core::activity::{self, Risk, Snapshot};
use tauri::State;
use tokio::sync::Mutex;

// Bound the number of simultaneous connections even if several views
// refresh rapidly. Never queue observations behind a previous sample.
#[derive(Default)]
pub(super) struct Monitors {
    activity: Mutex<()>,
    risk: Mutex<()>,
}

#[tauri::command]
pub async fn database_activity(
    state: State<'_, Desktop>,
    id: String,
    include_sql: Option<bool>,
) -> Result<Snapshot, String> {
    let _slot = state
        .monitors
        .activity
        .try_lock()
        .map_err(|_| "Activity refresh already in progress.")?;
    let (profile, password) = state.connection(&id)?;
    activity::snapshot(&profile, password.as_deref(), include_sql.unwrap_or(false)).await
}

#[tauri::command]
pub async fn transaction_risk(
    state: State<'_, Desktop>,
    id: String,
    token: String,
) -> Result<Risk, String> {
    let _slot = state
        .monitors
        .risk
        .try_lock()
        .map_err(|_| "Transaction observation already in progress.")?;
    let target = state.transactions.observer_target(&id, &token)?;
    let (profile, password) = state.connection(&id)?;
    let risk = activity::risk(&profile, password.as_deref(), target).await?;
    // A commit, timeout or new transaction may have raced the independent read.
    state.transactions.observer_target(&id, &token)?;
    Ok(risk)
}
