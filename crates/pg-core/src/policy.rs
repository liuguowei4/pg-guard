//! A confirmation authorizes one specific operation on one saved profile.
//! The renderer cannot bypass a warning with a boolean or provide SQL to apply a draft.
use crate::{
    diff::{self, Edit},
    guard::{self, Warning},
    postgres::Table,
    thresholds::Projection,
    Environment, Profile,
};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub struct Draft {
    pub table: Table,
    pub primary_key: Vec<String>,
    pub edits: Vec<Edit>,
}

enum Operation {
    Editor {
        sql: String,
        transaction: bool,
        projections: Vec<Projection>,
    },
    Grid {
        draft: Draft,
        sql: String,
    },
}

struct Pending {
    profile: Profile,
    operation: Operation,
    token: String,
    issued: Instant,
}

#[derive(Default)]
pub struct Policy(Option<Pending>);

const EXPIRED: &str = "Confirmation expired or changed. Review the operation again.";

impl Policy {
    fn issue(&mut self, profile: &Profile, operation: Operation) -> String {
        let token = Uuid::new_v4().to_string();
        self.0 = Some(Pending {
            profile: profile.clone(),
            operation,
            token: token.clone(),
            issued: Instant::now(),
        });
        token
    }

    fn consume(&mut self, profile: &Profile, token: &str) -> Result<Operation, String> {
        let pending = self.0.take().ok_or(EXPIRED)?;
        if pending.profile != *profile
            || pending.token != token
            || pending.issued.elapsed() > Duration::from_secs(300)
        {
            return Err(EXPIRED.into());
        }
        Ok(pending.operation)
    }

    pub fn authorize(
        &mut self,
        profile: &Profile,
        sql: &str,
        token: Option<&str>,
    ) -> Result<Option<(Vec<Warning>, String)>, String> {
        self.authorize_run(profile, sql, token, false)
    }

    pub fn authorize_run(
        &mut self,
        profile: &Profile,
        sql: &str,
        token: Option<&str>,
        transaction: bool,
    ) -> Result<Option<(Vec<Warning>, String)>, String> {
        let (warnings, _) = self.check_run(profile, sql, token, transaction)?;
        if warnings.is_empty() {
            return Ok(None);
        }
        Ok(Some((
            warnings,
            self.review_run(profile, sql, transaction, Vec::new()),
        )))
    }

    /// Check saved restrictions and consume any one-use confirmation first.
    /// The desktop augments these static warnings with the database estimates
    /// before issuing a ticket, without holding the policy lock across I/O.
    /// Confirmation returns the original projections bound to the exact SQL.
    pub fn check_run(
        &mut self,
        profile: &Profile,
        sql: &str,
        token: Option<&str>,
        transaction: bool,
    ) -> Result<(Vec<Warning>, Vec<Projection>), String> {
        if sql.trim().is_empty() || sql.len() > 1024 * 1024 || sql.contains('\0') {
            return Err("Enter SQL up to 1 MiB without NUL characters.".into());
        }
        if profile.read_only {
            if transaction {
                return Err("Read-only mode does not allow a managed write transaction.".into());
            }
            guard::check_read_only(sql)?;
            return Ok((Vec::new(), Vec::new()));
        }
        if let Some(token) = token {
            return match self.consume(profile, token)? {
                // A normal review can opt into a transaction, never the reverse.
                Operation::Editor {
                    sql: original,
                    transaction: required,
                    projections,
                } if original == sql && (!required || transaction) => Ok((Vec::new(), projections)),
                _ => Err(EXPIRED.into()),
            };
        }
        let warnings = guard::inspect(sql)?;
        if profile.environment == Environment::Prod || profile.guard {
            Ok((warnings, Vec::new()))
        } else {
            Ok((Vec::new(), Vec::new()))
        }
    }

    pub fn review_run(
        &mut self,
        profile: &Profile,
        sql: &str,
        transaction: bool,
        projections: Vec<Projection>,
    ) -> String {
        self.issue(
            profile,
            Operation::Editor {
                sql: sql.to_owned(),
                transaction,
                projections,
            },
        )
    }

    pub fn preview(&mut self, profile: &Profile, draft: Draft) -> Result<(String, String), String> {
        if profile.read_only {
            return Err("This connection is read-only.".into());
        }
        let sql = diff::preview(&draft.table, &draft.primary_key, &draft.edits)?;
        // Bind the exact preview to the one-use token. Only the structured draft
        // drives execution; the SQL is for display and optional local history.
        let token = self.issue(
            profile,
            Operation::Grid {
                draft,
                sql: sql.clone(),
            },
        );
        Ok((sql, token))
    }

    pub fn confirm(&mut self, profile: &Profile, token: &str) -> Result<(Draft, String), String> {
        if profile.read_only {
            return Err("This connection is read-only.".into());
        }
        match self.consume(profile, token)? {
            Operation::Grid { draft, sql } => Ok((draft, sql)),
            _ => Err(EXPIRED.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SQL: &str = "DELETE FROM sessions";

    #[test]
    fn comparison_uses_the_one_time_approved_plan() {
        let mut policy = Policy::default();
        let profile = Profile::default();
        let plan = || {
            vec![Projection {
                statement: 1,
                estimated: Some(120),
                reason: None,
                partial: false,
            }]
        };
        let token = policy.review_run(&profile, SQL, false, plan());
        assert!(policy
            .check_run(&profile, "SELECT 1", Some(&token), false)
            .is_err());
        assert!(policy.check_run(&profile, SQL, Some(&token), true).is_err());
        let token = policy.review_run(&profile, SQL, false, plan());
        let (_, rows) = policy.check_run(&profile, SQL, Some(&token), true).unwrap();
        assert_eq!(rows[0].estimated, Some(120));
        assert!(policy.check_run(&profile, SQL, Some(&token), true).is_err());
    }

    #[test]
    fn prod_ignores_guard_opt_out_and_requires_exact_one_use_confirmation() {
        let mut policy = Policy::default();
        let p = Profile {
            environment: Environment::Prod,
            ..Profile::default()
        };
        let token = policy.authorize(&p, SQL, None).unwrap().unwrap().1;
        assert!(policy
            .authorize(&p, "DELETE FROM other", Some(&token))
            .is_err());
        let token = policy.authorize(&p, SQL, None).unwrap().unwrap().1;
        let other = Profile {
            id: "second".into(),
            ..p.clone()
        };
        assert!(policy.authorize(&other, SQL, Some(&token)).is_err());
        let token = policy.authorize(&p, SQL, None).unwrap().unwrap().1;
        assert!(policy.authorize(&p, SQL, Some(&token)).unwrap().is_none());
        assert!(policy.authorize(&p, SQL, Some(&token)).is_err());
    }

    #[test]
    fn a_transaction_review_cannot_be_replayed_as_autocommit() {
        let mut policy = Policy::default();
        let p = Profile {
            guard: true,
            ..Profile::default()
        };
        let token = policy
            .authorize_run(&p, SQL, None, true)
            .unwrap()
            .unwrap()
            .1;
        assert!(policy.authorize(&p, SQL, Some(&token)).is_err());
        let token = policy.authorize(&p, SQL, None).unwrap().unwrap().1;
        assert!(policy
            .authorize_run(&p, SQL, Some(&token), true)
            .unwrap()
            .is_none());
        assert!(policy.authorize_run(&p, SQL, Some(&token), true).is_err());
    }

    #[test]
    fn toggling_read_only_blocks_editor_and_grid() {
        let mut policy = Policy::default();
        let mut p = Profile {
            guard: true,
            ..Profile::default()
        };
        let token = policy.authorize(&p, SQL, None).unwrap().unwrap().1;
        p.read_only = true;
        assert!(policy.authorize(&p, SQL, Some(&token)).is_err());
        assert!(policy.confirm(&p, &token).is_err());
        assert!(policy.authorize(&p, "SELECT 1", None).unwrap().is_none());
    }
}
