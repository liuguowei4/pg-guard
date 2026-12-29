//! One pending editor transaction for the single workbench. The webview
//! receives a capability, never a session handle or an arbitrary SQL endpoint.
use pg_core::{transaction::Transaction, Profile};
use serde::Serialize;
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::time::{sleep_until, Instant};
use uuid::Uuid;

pub const REVIEW_TIME: Duration = Duration::from_secs(120);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ticket {
    token: String,
    remaining_ms: u64,
}

pub struct Held {
    pub session: Transaction,
    pub profile: Profile,
    pub history: Option<String>,
    pub duration: Duration,
    token: String,
    deadline: Instant,
}

impl Held {
    fn matches(&self, id: &str, token: &str) -> bool {
        self.profile.id == id && self.token == token
    }

    pub fn remaining(&self) -> u64 {
        if self.session.is_closed() {
            return 0;
        }
        self.deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as u64
    }
}

#[derive(Default)]
pub struct Transactions(Arc<Mutex<Option<Held>>>);

impl Transactions {
    fn lock(&self) -> Result<MutexGuard<'_, Option<Held>>, String> {
        self.0
            .lock()
            .map_err(|_| "Transaction state unavailable.".into())
    }

    pub fn ensure_idle(&self) -> Result<(), String> {
        let mut slot = self.lock()?;
        if let Some(held) = slot.as_ref() {
            if held.remaining() > 0 {
                return Err("Commit or roll back the pending transaction first.".into());
            }
            slot.take();
        }
        Ok(())
    }

    pub fn hold(
        &self,
        session: Transaction,
        profile: Profile,
        history: Option<String>,
        duration: Duration,
        ttl: Duration,
    ) -> Result<Ticket, String> {
        let token = Uuid::new_v4().to_string();
        let deadline = Instant::now() + ttl;
        let mut slot = self.lock()?;
        if slot.is_some() {
            return Err("Another transaction is pending.".into());
        }
        *slot = Some(Held {
            session,
            profile,
            history,
            duration,
            token: token.clone(),
            deadline,
        });
        let weak = Arc::downgrade(&self.0);
        let expected = token.clone();
        tokio::spawn(async move {
            sleep_until(deadline).await;
            // The timer may outlive a decision. Never touch a newer batch.
            let expired = weak.upgrade().and_then(|state| {
                let mut slot = state.lock().ok()?;
                if slot.as_ref()?.token != expected {
                    return None;
                }
                slot.take()
            });
            if let Some(held) = expired {
                let _ = held.session.finish(false).await;
            }
        });
        Ok(Ticket {
            token,
            remaining_ms: ttl.as_millis() as u64,
        })
    }

    pub fn remaining(&self, id: &str, token: &str) -> Result<u64, String> {
        Ok(self
            .lock()?
            .as_ref()
            .filter(|t| t.matches(id, token))
            .map_or(0, Held::remaining))
    }

    pub fn take(&self, id: &str, token: &str) -> Result<Held, String> {
        self.lock()?
            .take_if(|t| t.matches(id, token))
            .ok_or_else(|| {
                "Transaction expired, already finished or belongs to another connection.".into()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_core::{postgres, transaction};
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    #[ignore = "requires a disposable loopback PostgreSQL cluster"]
    async fn expiry_releases_locks_and_discards_writes_without_the_webview() {
        let profile = Profile {
            id: "expiry".into(),
            host: "127.0.0.1".into(),
            port: std::env::var("PG_GUARD_TEST_PORT")
                .unwrap()
                .parse()
                .unwrap(),
            database: std::env::var("PG_GUARD_TEST_DATABASE").unwrap_or_else(|_| "postgres".into()),
            user: "postgres".into(),
            ..Profile::default()
        };
        let password = std::env::var("PG_GUARD_TEST_PASSWORD").ok();
        let query = |sql: String| {
            let p = &profile;
            let secret = password.as_deref();
            async move {
                postgres::query(p, secret, &sql, false, CancellationToken::new())
                    .await
                    .unwrap()
            }
        };
        let table = format!("public.expiry_{}", Uuid::new_v4().simple());
        query(format!(
            "CREATE TABLE {table}(n int); INSERT INTO {table} VALUES (1)"
        ))
        .await;
        let (_, session) = transaction::run(
            &profile,
            password.as_deref(),
            &format!("UPDATE {table} SET n=2"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let state = Transactions::default();
        let ticket = state
            .hold(
                session.unwrap(),
                profile.clone(),
                None,
                Duration::ZERO,
                Duration::from_millis(150),
            )
            .unwrap();
        assert!(state.ensure_idle().is_err());
        // FOR UPDATE must acquire the lock held by the uncommitted writer.
        let observed = query(format!(
            "SET lock_timeout='5s'; SELECT n FROM {table} FOR UPDATE"
        ))
        .await;
        assert_eq!(observed.rows[0][0].as_deref(), Some("1"));
        assert!(state.lock().unwrap().is_none());
        assert!(state.take(&profile.id, &ticket.token).is_err());
        state.ensure_idle().unwrap();
        query(format!("DROP TABLE {table}")).await;
    }
}
