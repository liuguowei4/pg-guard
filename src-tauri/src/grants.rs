//! One in-memory write grant per workbench. Neither a saved profile nor a
//! warning confirmation can replace the capability returned by unlock_writes.
use pg_core::{Environment, Profile};
use serde::Serialize;
use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime},
};
use tokio::time::{sleep, Instant};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const EXPIRED: &str =
    "Temporary writes expired or locked. Unlock Prod and review the operation again.";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Authorization {
    pub token: String,
    remaining_ms: u64,
    once: bool,
}

#[derive(Clone)]
pub struct Grant {
    id: String,
    token: String,
    deadline: Instant,
    wall_deadline: SystemTime,
    once: bool,
    stop: CancellationToken,
    claimed: Arc<AtomicBool>,
}

impl Grant {
    pub fn remaining(&self) -> Duration {
        if self.stop.is_cancelled() {
            return Duration::ZERO;
        }
        // A suspended computer may stop the monotonic clock on some platforms.
        let left = self.deadline.saturating_duration_since(Instant::now()).min(
            self.wall_deadline
                .duration_since(SystemTime::now())
                .unwrap_or_default(),
        );
        if left.is_zero() {
            self.stop.cancel();
        }
        left
    }

    pub fn check(&self) -> Result<(), String> {
        if self.remaining().as_millis() == 0 {
            return Err(EXPIRED.into());
        }
        Ok(())
    }

    fn matches(&self, id: &str, token: &str) -> bool {
        self.id == id && self.token == token
    }
}

/// Desktop::begin serializes new work and rejects it while a review is open.
/// Transfer this guard into the pending transaction. Errors and cancellation
/// spend a one-shot grant too, but estimates and previews never acquire it.
pub struct WriteAccess(pub Grant);

impl Drop for WriteAccess {
    fn drop(&mut self) {
        if self.0.once {
            self.0.stop.cancel();
        }
    }
}

impl WriteAccess {
    pub fn start(grant: Option<Grant>) -> Result<Option<Self>, String> {
        grant
            .map(|g| {
                g.check()?;
                if g.once && g.claimed.swap(true, Ordering::AcqRel) {
                    return Err(EXPIRED.into());
                }
                Ok(Self(g))
            })
            .transpose()
    }

    pub async fn run<T>(
        access: &Option<Self>,
        cancel: &CancellationToken,
        operation: impl Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        let Some(access) = access else {
            return operation.await;
        };
        tokio::pin!(operation);
        tokio::select! {
            biased;
            _ = access.0.stop.cancelled() => {
                // Let the session send PostgreSQL a cancellation request before
                // dropping the connection. Long queries may otherwise keep locks.
                cancel.cancel();
                let _ = operation.await;
                Err(EXPIRED.into())
            },
            result = &mut operation => result,
        }
    }

    pub fn cancellation(&self) -> CancellationToken {
        self.0.stop.clone()
    }
}

#[derive(Default)]
pub struct Grants(Mutex<Option<Grant>>);

impl Grants {
    pub fn unlock(&self, profile: &Profile, minutes: u8) -> Result<Authorization, String> {
        if profile.environment != Environment::Prod || !matches!(minutes, 0 | 5 | 15 | 30) {
            return Err("Choose one Prod operation or 5, 15 or 30 minutes.".into());
        }
        let ttl = Duration::from_secs(u64::from(if minutes == 0 { 5 } else { minutes }) * 60);
        self.issue(&profile.id, ttl, minutes == 0)
    }

    pub(crate) fn issue(
        &self,
        id: &str,
        ttl: Duration,
        once: bool,
    ) -> Result<Authorization, String> {
        let token = Uuid::new_v4().to_string();
        let deadline = Instant::now() + ttl;
        let stop = CancellationToken::new();
        let grant = Grant {
            id: id.into(),
            token: token.clone(),
            once,
            deadline,
            wall_deadline: SystemTime::now() + ttl,
            stop,
            claimed: Arc::default(),
        };
        if let Some(old) = self.0.lock().map_err(|_| EXPIRED)?.replace(grant.clone()) {
            old.stop.cancel();
        }
        tokio::spawn(async move {
            // Reconcile both clocks even if the webview never polls after sleep.
            loop {
                let left = grant.remaining();
                tokio::select! {
                    _ = sleep(left.min(Duration::from_secs(1))) => (),
                    _ = grant.stop.cancelled() => break,
                }
            }
        });
        Ok(Authorization {
            token,
            remaining_ms: ttl.as_millis() as u64,
            once,
        })
    }

    pub fn revoke(&self, target: Option<(&str, &str)>) -> Result<(), String> {
        let mut slot = self.0.lock().map_err(|_| EXPIRED)?;
        if let Some(grant) = slot.take_if(|g| target.is_none_or(|(id, token)| g.matches(id, token)))
        {
            grant.stop.cancel();
        }
        Ok(())
    }

    pub fn status(&self, id: &str, token: &str) -> Result<u64, String> {
        let slot = self.0.lock().map_err(|_| EXPIRED)?;
        Ok(slot
            .as_ref()
            .filter(|g| g.matches(id, token))
            .map_or(0, |g| g.remaining().as_millis() as u64))
    }

    pub fn authorize(
        &self,
        profile: &mut Profile,
        token: Option<&str>,
    ) -> Result<Option<Grant>, String> {
        let Some(token) = token else { return Ok(None) };
        let slot = self.0.lock().map_err(|_| EXPIRED)?;
        let grant = slot
            .as_ref()
            .filter(|g| profile.environment == Environment::Prod && g.matches(&profile.id, token))
            .ok_or(EXPIRED)?;
        grant.check()?;
        // Only the execution-local copy changes. The store always returns a locked Prod.
        profile.read_only = false;
        Ok(Some(grant.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wall_deadline_also_cancels_a_suspended_grant() {
        let grants = Grants::default();
        let p = Profile {
            id: "wall".into(),
            environment: Environment::Prod,
            ..Default::default()
        };
        let token = grants.unlock(&p, 5).unwrap().token;
        let mut grant = grants
            .authorize(&mut p.clone(), Some(&token))
            .unwrap()
            .unwrap();
        grant.wall_deadline = SystemTime::UNIX_EPOCH;
        assert!(grant.check().is_err());
        assert!(grant.stop.is_cancelled());
        assert_eq!(grants.status(&p.id, &token).unwrap(), 0);
    }

    #[tokio::test]
    async fn grants_are_scoped_replaced_and_spent_on_drop() {
        let grants = Grants::default();
        let mut p = Profile {
            id: "a".into(),
            environment: Environment::Prod,
            read_only: true,
            ..Default::default()
        };
        assert!(grants.unlock(&p, 1).is_err());
        let old = grants.unlock(&p, 30).unwrap();
        let current = grants.unlock(&p, 0).unwrap();
        assert_eq!(grants.status("a", &old.token).unwrap(), 0);
        grants.revoke(Some(("a", &old.token))).unwrap();
        assert_eq!(grants.status("b", &current.token).unwrap(), 0);
        let grant = grants.authorize(&mut p, Some(&current.token)).unwrap();
        assert!(!p.read_only);
        assert!(grants.status("a", &current.token).unwrap() > 0);
        let first = WriteAccess::start(grant.clone()).unwrap();
        assert!(WriteAccess::start(grant).is_err());
        drop(first);
        assert_eq!(grants.status("a", &current.token).unwrap(), 0);
    }
}
