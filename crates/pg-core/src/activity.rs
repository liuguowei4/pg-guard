//! Point-in-time PostgreSQL activity for the connected database. These fixed
//! catalog reads use a separate, short-lived connection, including during review.
use std::time::{Duration, SystemTime};

use serde::Serialize;
use tokio::time::timeout;
use tokio_postgres::{types::Type, Client};

use crate::{
    postgres::{connect, db_error},
    Profile,
};

const SESSION_LIMIT: usize = 500;
const BLOCKER_LIMIT: usize = 64;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub sessions: Vec<ActivitySession>,
    pub truncated: bool,
    pub limited: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivitySession {
    pub pid: i32,
    pub user: Option<String>,
    pub application: Option<String>,
    pub state: Option<String>,
    pub query_ms: Option<u64>,
    pub transaction_ms: Option<u64>,
    pub wait_type: Option<String>,
    pub wait_event: Option<String>,
    pub blockers: Vec<i32>,
    pub sql: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Risk {
    pub pid: i32,
    pub transaction_ms: Option<u64>,
    /// Direct waiters only. With limited visibility this is a lower bound.
    pub blocked_pids: Vec<i32>,
    pub limited: bool,
}

/// The exact PostgreSQL transaction start is also reported as xact_start in
/// pg_stat_activity. A PID alone can be reused, even on the same pooled session.
#[derive(Clone, Copy, Debug)]
pub struct Identity {
    pub pid: i32,
    started: SystemTime,
}

impl Identity {
    pub(crate) async fn capture(client: &Client) -> Result<Self, tokio_postgres::Error> {
        let row = client
            .query_typed_one(
                "SELECT pg_catalog.pg_backend_pid(), pg_catalog.transaction_timestamp()",
                &[],
            )
            .await?;
        Ok(Self {
            pid: row.try_get(0)?,
            started: row.try_get(1)?,
        })
    }
}

// PostgreSQL takes a lock-manager lock in pg_blocking_pids. Limit the sample
// before probing, and only probe observed lock waits. Keep masked rows so a
// restricted connection cannot report a false all-clear. Both limits fetch
// one extra entry to detect overflow.
const ACTIVITY: &str = "
    WITH sampled AS MATERIALIZED (
        SELECT pid, usename::text, application_name, state, query_start, xact_start,
               wait_event_type, wait_event,
               CASE WHEN $1 AND state IS NOT NULL AND state <> 'disabled'
                    THEN left(query, 1024) END AS preview
          FROM pg_catalog.pg_stat_activity
         WHERE datname = current_database() AND pid <> pg_backend_pid()
         ORDER BY (pid = $2) DESC, (wait_event_type IS NOT DISTINCT FROM 'Lock') DESC,
                  (state = 'active') DESC NULLS LAST,
                  xact_start NULLS LAST, query_start NULLS LAST, pid
         LIMIT $3
    )
    SELECT pid, usename, application_name, state,
           CASE WHEN state = 'active' THEN query_start END AS active_since,
           xact_start, wait_event_type, wait_event, preview,
           CASE WHEN wait_event_type = 'Lock'
                THEN (pg_blocking_pids(pid))[1:$4] ELSE '{}'::int[] END AS blockers,
           statement_timestamp() AS sampled_at
      FROM sampled";

fn elapsed(now: SystemTime, since: Option<SystemTime>) -> Option<u64> {
    since.map(|then| now.duration_since(then).unwrap_or_default().as_millis() as u64)
}

async fn sample(
    profile: &Profile,
    password: Option<&str>,
    include_sql: bool,
    subject: Option<Identity>,
) -> Result<Snapshot, String> {
    let session = connect(profile, password).await?;
    let client = &session.client;
    client
        .batch_execute(
            "BEGIN READ ONLY;
             SET LOCAL search_path = pg_catalog;
             SET LOCAL lock_timeout = '250ms';
             SET LOCAL statement_timeout = '2s'",
        )
        .await
        .map_err(db_error)?;
    let mut rows = client
        .query_typed(
            ACTIVITY,
            &[
                (&include_sql, Type::BOOL),
                (&subject.map_or(0, |id| id.pid), Type::INT4),
                (&(SESSION_LIMIT as i64 + 1), Type::INT8),
                (&(BLOCKER_LIMIT as i32 + 1), Type::INT4),
            ],
        )
        .await
        .map_err(db_error)?;
    client.batch_execute("ROLLBACK").await.map_err(db_error)?;
    let truncated = rows.len() > SESSION_LIMIT;
    rows.truncate(SESSION_LIMIT);
    let mut matched = false;
    let mut limited = false;
    let mut sessions = Vec::with_capacity(rows.len());
    for row in rows {
        let pid = row.try_get("pid").map_err(db_error)?;
        let started = row.try_get("xact_start").map_err(db_error)?;
        matched |= subject.is_some_and(|id| pid == id.pid && Some(id.started) == started);
        let now = row.try_get("sampled_at").map_err(db_error)?;
        let state: Option<String> = row.try_get("state").map_err(db_error)?;
        let wait_type: Option<String> = row.try_get("wait_event_type").map_err(db_error)?;
        let mut blockers: Vec<i32> = row.try_get("blockers").map_err(db_error)?;
        limited |= matches!(state.as_deref(), None | Some("disabled"))
            || (wait_type.as_deref() == Some("Lock") && blockers.is_empty())
            || blockers.len() > BLOCKER_LIMIT;
        // Parallel workers can return the same leader more than once. PID 0
        // represents a prepared transaction and must remain in the graph.
        blockers.truncate(BLOCKER_LIMIT);
        blockers.sort_unstable();
        blockers.dedup();
        sessions.push(ActivitySession {
            pid,
            user: row.try_get("usename").map_err(db_error)?,
            application: row.try_get("application_name").map_err(db_error)?,
            state,
            query_ms: elapsed(now, row.try_get("active_since").map_err(db_error)?),
            transaction_ms: elapsed(now, started),
            wait_type,
            wait_event: row.try_get("wait_event").map_err(db_error)?,
            blockers,
            sql: row.try_get("preview").map_err(db_error)?,
        });
    }
    if subject.is_some() && !matched {
        return Err("The reviewed transaction could not be identified on this server.".into());
    }
    Ok(Snapshot {
        sessions,
        truncated,
        limited,
    })
}

pub async fn snapshot(
    profile: &Profile,
    password: Option<&str>,
    include_sql: bool,
) -> Result<Snapshot, String> {
    timeout(
        Duration::from_secs(5),
        sample(profile, password, include_sql, None),
    )
    .await
    .map_err(|_| "Activity check timed out.")?
}

pub async fn risk(
    profile: &Profile,
    password: Option<&str>,
    identity: Identity,
) -> Result<Risk, String> {
    let snapshot = timeout(
        Duration::from_secs(5),
        sample(profile, password, false, Some(identity)),
    )
    .await
    .map_err(|_| "Transaction risk check timed out.")??;
    let mut transaction_ms = None;
    let mut blocked_pids = Vec::new();
    for session in snapshot.sessions {
        if session.pid == identity.pid {
            transaction_ms = session.transaction_ms;
        } else if session.blockers.contains(&identity.pid) {
            blocked_pids.push(session.pid);
        }
    }
    blocked_pids.sort_unstable();
    Ok(Risk {
        pid: identity.pid,
        transaction_ms,
        blocked_pids,
        limited: snapshot.truncated || snapshot.limited,
    })
}
