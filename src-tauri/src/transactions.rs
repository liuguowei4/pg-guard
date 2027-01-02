//! One pending editor or Draft Diff transaction for the single workbench. The webview
//! receives a capability, never a session handle or an arbitrary SQL endpoint.
use crate::grants::WriteAccess;
use pg_core::{transaction::Transaction, HistorySource, Profile};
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
    affected: Option<u64>,
    partial: bool,
    over_limit: bool,
}

pub struct Review {
    pub profile: Profile,
    pub history: Option<(String, HistorySource)>,
    pub duration: Duration,
    pub affected: Option<u64>,
    pub partial: bool,
    pub access: Option<WriteAccess>,
}

impl Review {
    fn over_limit(&self) -> bool {
        self.profile.guard
            && self
                .affected
                .is_some_and(|rows| rows > self.profile.thresholds.transaction)
    }
}

pub struct Held {
    pub session: Transaction,
    pub review: Review,
    token: String,
    deadline: Instant,
}

impl Held {
    fn matches(&self, id: &str, token: &str) -> bool {
        self.review.profile.id == id && self.token == token
    }

    pub fn remaining(&self) -> u64 {
        if self.session.is_closed() {
            return 0;
        }
        let ttl = self.deadline.saturating_duration_since(Instant::now());
        self.review
            .access
            .as_ref()
            .map_or(ttl, |access| ttl.min(access.0.remaining()))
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
        review: Review,
        ttl: Duration,
    ) -> Result<Ticket, String> {
        let mut ttl = ttl;
        let mut revoked = tokio_util::sync::CancellationToken::new();
        if let Some(access) = &review.access {
            access.0.check()?;
            ttl = ttl.min(access.0.remaining());
            revoked = access.cancellation();
        }
        let token = Uuid::new_v4().to_string();
        let deadline = Instant::now() + ttl;
        let affected = review.affected;
        let partial = review.partial;
        let over_limit = review.over_limit();
        let mut slot = self.lock()?;
        if slot.is_some() {
            return Err("Another transaction is pending.".into());
        }
        *slot = Some(Held {
            session,
            review,
            token: token.clone(),
            deadline,
        });
        let weak = Arc::downgrade(&self.0);
        let expected = token.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = sleep_until(deadline) => (),
                _ = revoked.cancelled() => (),
            }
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
            affected,
            partial,
            over_limit,
        })
    }

    pub fn remaining(&self, id: &str, token: &str) -> Result<u64, String> {
        Ok(self
            .lock()?
            .as_ref()
            .filter(|t| t.matches(id, token))
            .map_or(0, Held::remaining))
    }

    /// Copy only the backend identity. The observer cannot use the held
    /// session or extend the review window, even if its own connection stalls.
    pub fn observer_target(
        &self,
        id: &str,
        token: &str,
    ) -> Result<pg_core::activity::Identity, String> {
        self.lock()?
            .as_ref()
            .filter(|t| t.matches(id, token) && t.remaining() > 0)
            .and_then(|t| t.session.identity())
            .ok_or_else(|| "Cannot identify the pending transaction.".into())
    }

    pub fn take(
        &self,
        id: &str,
        token: &str,
        commit: bool,
        acknowledged: Option<u64>,
    ) -> Result<Held, String> {
        let mut slot = self.lock()?;
        let held = slot
            .as_ref()
            .filter(|t| t.matches(id, token))
            .ok_or("Transaction expired, already finished or belongs to another connection.")?;
        if commit
            && held.remaining() > 0
            && held.review.over_limit()
            && acknowledged != held.review.affected
        {
            return Err("Confirm the actual affected row count before committing.".into());
        }
        Ok(slot.take().expect("checked pending transaction under lock"))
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
                Review {
                    profile: profile.clone(),
                    history: None,
                    duration: Duration::ZERO,
                    access: None,
                    affected: Some(1),
                    partial: false,
                },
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
        assert!(state.take(&profile.id, &ticket.token, true, None).is_err());
        state.ensure_idle().unwrap();

        // A shorter grant must win even when the renderer never polls or closes.
        let (_, session) = transaction::run(
            &profile,
            password.as_deref(),
            &format!("UPDATE {table} SET n=3"),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let prod = Profile {
            environment: pg_core::Environment::Prod,
            read_only: true,
            guard: true,
            ..profile.clone()
        };
        let grants = crate::grants::Grants::default();
        let token = grants
            .issue(&profile.id, Duration::from_millis(300), false)
            .unwrap()
            .token;
        let access =
            WriteAccess::start(grants.authorize(&mut prod.clone(), Some(&token)).unwrap()).unwrap();
        let ticket = state
            .hold(
                session.unwrap(),
                Review {
                    profile: prod,
                    history: None,
                    duration: Duration::ZERO,
                    access,
                    affected: Some(1),
                    partial: false,
                },
                REVIEW_TIME,
            )
            .unwrap();
        assert!(ticket.remaining_ms <= 300);
        let observed = query(format!(
            "SET lock_timeout='5s'; SELECT n FROM {table} FOR UPDATE"
        ))
        .await;
        assert_eq!(observed.rows[0][0].as_deref(), Some("1"));
        assert_eq!(grants.status(&profile.id, &token).unwrap(), 0);
        assert!(state.take(&profile.id, &ticket.token, true, None).is_err());

        // Exercise expiration while the server is still running a batch. The
        // prior UPDATE must release its row lock well before pg_sleep returns.
        let mut active = Profile {
            environment: pg_core::Environment::Prod,
            read_only: true,
            guard: true,
            ..profile.clone()
        };
        let token = grants
            .issue(&profile.id, Duration::from_secs(1), false)
            .unwrap()
            .token;
        let access =
            WriteAccess::start(grants.authorize(&mut active, Some(&token)).unwrap()).unwrap();
        let cancel = CancellationToken::new();
        let sql = format!("UPDATE {table} SET n=4; SELECT pg_sleep(30)");
        let run = WriteAccess::run(
            &access,
            &cancel,
            transaction::run(&active, password.as_deref(), &sql, cancel.clone()),
        );
        let outcome = tokio::time::timeout(Duration::from_secs(10), run)
            .await
            .unwrap();
        assert!(outcome.is_err() && cancel.is_cancelled());
        let observed = query(format!(
            "SET lock_timeout='5s'; SELECT n FROM {table} FOR UPDATE"
        ))
        .await;
        assert_eq!(observed.rows[0][0].as_deref(), Some("1"));
        query(format!("DROP TABLE {table}")).await;
    }
}
