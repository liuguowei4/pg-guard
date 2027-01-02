//! Add impact-based reviews to syntax warnings. An estimate may escalate the
//! review, never clear a syntax warning or replace the actual command counts.
use crate::{
    guard::{parse_for_audit, Warning},
    impact::{self, Estimate},
    Environment, Profile, RowThresholds,
};
use sqlparser::ast::{Expr, ObjectType, Statement, Value, Visit, Visitor};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::ControlFlow,
};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct Assessment {
    pub warnings: Vec<Warning>,
    pub notices: Vec<Warning>,
    /// Only statements visible in the preflight warning dialog.
    pub estimates: Vec<Estimate>,
    /// All writes, including estimates below the notice threshold.
    pub projections: Vec<Projection>,
    pub require_transaction: bool,
}

pub struct Projection {
    pub statement: usize,
    pub estimated: Option<u64>,
    pub partial: bool,
    pub reason: Option<String>,
}

#[derive(Default)]
struct Writes {
    count: usize,
    // The number of rows entering an INSERT is not an UPDATE/DELETE estimate.
    check_impact: bool,
}

impl Visitor for Writes {
    type Break = ();

    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<()> {
        match statement {
            Statement::Update { .. } | Statement::Delete(_) | Statement::Merge { .. } => {
                self.check_impact = true;
                self.count += 1;
            }
            Statement::Insert(_) => self.count += 1,
            _ => {}
        }
        ControlFlow::Continue(())
    }
}

fn writes(statement: &Statement) -> Writes {
    let mut result = Writes::default();
    match statement {
        Statement::Query(_)
        | Statement::Update { .. }
        | Statement::Delete(_)
        | Statement::Merge { .. }
        | Statement::Insert(_) => {}
        Statement::Explain {
            analyze, options, ..
        } => {
            // EXPLAIN alone never executes the write. ANALYZE options are
            // never forwarded to an estimate, even if execution was requested.
            let runs = *analyze || options.iter().flatten().any(|option| {
                matches!(option.name.value.to_ascii_lowercase().as_str(), "analyze" | "analyse")
                    && !matches!(&option.arg, Some(Expr::Value(v)) if matches!(v.value, Value::Boolean(false)))
            });
            if !runs {
                return result;
            }
        }
        _ => return result,
    }
    let _ = statement.visit(&mut result);
    result
}

fn unreported(stmt: &Statement, writes: &Writes) -> bool {
    let reported = matches!(
        impact::outer_statement(stmt),
        Statement::Insert(_)
            | Statement::Update { .. }
            | Statement::Delete(_)
            | Statement::Merge { .. }
    );
    writes.count > usize::from(reported)
}

/// A PostgreSQL completion tag counts only the outer write. A modifying CTE
/// or EXPLAIN ANALYZE may have changed data not represented by that count.
pub fn has_unreported_writes(sql: &str) -> bool {
    parse_for_audit(sql).is_none_or(|statements| {
        statements
            .iter()
            .any(|stmt| unreported(stmt, &writes(stmt)))
    })
}

// A plain EXPLAIN can have a warning and a plan, but runs no write. Conversely,
// an INSERT has a real completion count even when no plan was requested.
fn write_targets(statements: &[Statement]) -> (BTreeSet<usize>, BTreeMap<usize, Projection>) {
    let mut targets = BTreeSet::new();
    let mut projections = BTreeMap::new();
    for (i, stmt) in statements.iter().enumerate() {
        let writes = writes(stmt);
        let statement = i + 1;
        if writes.check_impact {
            targets.insert(statement);
        }
        if writes.count > 0
            || matches!(
                stmt,
                Statement::Truncate { .. }
                    | Statement::Drop {
                        object_type: ObjectType::Table,
                        ..
                    }
            )
        {
            projections.insert(
                statement,
                Projection {
                    statement,
                    estimated: None,
                    partial: unreported(stmt, &writes),
                    reason: None,
                },
            );
        }
    }
    (targets, projections)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Normal,
    Notice,
    Confirm,
    Transaction,
}

fn level(rows: u64, limits: RowThresholds) -> Level {
    if rows > limits.transaction {
        Level::Transaction
    } else if rows > limits.confirm {
        Level::Confirm
    } else if rows > limits.notice {
        Level::Notice
    } else {
        Level::Normal
    }
}

impl Assessment {
    fn flag(&mut self, statement: usize, severity: Level, message: String) {
        let code = match severity {
            Level::Normal => return,
            Level::Notice => "ROW_NOTICE",
            Level::Confirm => "ROW_CONFIRM",
            Level::Transaction => "ROW_TRANSACTION",
        };
        let warning = Warning {
            statement,
            code: code.into(),
            message,
        };
        if severity == Level::Notice {
            self.notices.push(warning);
        } else {
            self.require_transaction |= severity == Level::Transaction;
            self.warnings.push(warning);
        }
    }
}

fn classify(
    profile: &Profile,
    warnings: Vec<Warning>,
    estimates: Vec<Estimate>,
    targets: &BTreeSet<usize>,
) -> Assessment {
    let mut review = Assessment {
        warnings,
        ..Assessment::default()
    };
    let limits = profile.thresholds;
    let mut total = 0_u64;
    let mut highest = Level::Normal;
    let mut last = 0;
    // Count row operations, even when two statements could touch the same row.
    for estimate in estimates.iter().filter(|e| targets.contains(&e.statement)) {
        let statement = estimate.statement;
        let Some(rows) = estimate.rows else {
            if profile.environment == Environment::Prod {
                review.warnings.push(Warning {
                    statement,
                    code: "ROW_ESTIMATE_UNKNOWN".into(),
                    message: "The affected row count is unknown. Review this production write."
                        .into(),
                });
            }
            continue;
        };
        total = total.saturating_add(rows);
        last = statement;
        let severity = level(rows, limits);
        highest = highest.max(severity);
        let message = match severity {
            Level::Normal => continue,
            Level::Notice => format!("Statement {statement} was estimated to affect {rows} rows, above the notice threshold of {}.", limits.notice),
            Level::Confirm => format!("Estimated impact exceeds {} rows. Confirm before running.", limits.confirm),
            Level::Transaction => format!("Estimated impact exceeds {} rows. Transaction review is required.", limits.transaction),
        };
        review.flag(statement, severity, message);
    }
    let combined = level(total, limits);
    if combined > highest {
        let action = match combined {
            Level::Transaction => " Transaction review is required.",
            Level::Confirm => " Confirm before running.",
            _ => "",
        };
        review.flag(
            last,
            combined,
            format!("Combined estimates for this batch total {total} row operations.{action}"),
        );
    }
    review.warnings.sort_by_key(|w| w.statement);
    let visible: BTreeSet<_> = review
        .warnings
        .iter()
        .chain(&review.notices)
        .map(|w| w.statement)
        .collect();
    review.estimates = estimates
        .into_iter()
        .filter(|e| visible.contains(&e.statement))
        .collect();
    review
}

pub async fn assess(
    profile: &Profile,
    password: Option<&str>,
    sql: &str,
    warnings: Vec<Warning>,
    cancel: CancellationToken,
) -> Assessment {
    if !profile.guard && profile.environment != Environment::Prod {
        return Assessment::default();
    }
    let statements = parse_for_audit(sql).unwrap_or_default();
    let (targets, mut projections) = write_targets(&statements);
    let estimates = impact::estimate_for(
        profile,
        password,
        sql,
        &warnings,
        &statements,
        &targets,
        cancel,
    )
    .await;
    // Share the original EXPLAIN results with the post-execution comparison.
    // Never rerun probes at confirmation or after the data has changed.
    for estimate in &estimates {
        if let Some(row) = projections.get_mut(&estimate.statement) {
            row.estimated = estimate.rows;
            row.reason.clone_from(&estimate.reason);
        }
    }
    let mut assessment = classify(profile, warnings, estimates, &targets);
    assessment.projections = projections.into_values().collect();
    assessment
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard;

    fn assessment(rows: &[u64]) -> Assessment {
        let estimates = rows
            .iter()
            .enumerate()
            .map(|(i, &n)| Estimate {
                statement: i + 1,
                rows: Some(n),
                reason: None,
            })
            .collect();
        classify(
            &Profile::default(),
            Vec::new(),
            estimates,
            &(1..=rows.len()).collect(),
        )
    }

    #[test]
    fn strict_thresholds_apply_per_write_and_to_the_whole_batch() {
        for (batch, notices, warnings, transaction) in [
            (&[10][..], 0, 0, false),
            (&[11], 1, 0, false),
            (&[100], 1, 0, false),
            (&[101], 0, 1, false),
            (&[1000], 0, 1, false),
            (&[1001], 0, 1, true),
            (&[5, 6], 1, 0, false),
            (&[50, 51], 2, 1, false),
            (&[501, 500], 0, 3, true),
            (&[u64::MAX, 1], 0, 1, true),
        ] {
            let result = assessment(batch);
            assert_eq!(result.notices.len(), notices, "{batch:?}");
            assert_eq!(result.warnings.len(), warnings, "{batch:?}");
            assert_eq!(result.require_transaction, transaction, "{batch:?}");
        }
    }

    #[test]
    fn unreported_writes_include_ctes_and_executed_plans() {
        for sql in [
            "WITH old AS (DELETE FROM t WHERE id=1 RETURNING *) SELECT * FROM old",
            "WITH old AS (UPDATE t SET x=1 RETURNING *) UPDATE u SET x=2",
            "WITH added AS (INSERT INTO t VALUES (1) RETURNING *) SELECT * FROM added",
            "EXPLAIN ANALYZE UPDATE t SET x=0 WHERE id=9",
            "EXPLAIN (ANALYZE TRUE) DELETE FROM t WHERE id=1",
        ] {
            assert!(has_unreported_writes(sql), "{sql}");
        }
        for sql in [
            "SELECT 1; UPDATE t SET x=2 WHERE id=22",
            "WITH t AS (SELECT 1) UPDATE u SET x=1 WHERE id=3",
            "WITH t AS (SELECT 1) INSERT INTO u SELECT * FROM t",
            "EXPLAIN (FORMAT JSON) DELETE FROM t",
            "EXPLAIN UPDATE t SET x=1",
            "EXPLAIN ANALYZE SELECT 1",
        ] {
            assert!(!has_unreported_writes(sql), "{sql}");
        }
    }

    #[tokio::test]
    async fn unavailable_probes_require_prod_review_even_with_the_guard_switch_off() {
        let sql = "SELECT 1; UPDATE ONLY t SET n=1 WHERE id>1; EXPLAIN DELETE FROM t WHERE id=3;
            WITH old AS (DELETE FROM t WHERE id=1 RETURNING *) SELECT * FROM old;
            WITH q AS (SELECT 1) UPDATE t SET n=2 WHERE id=1;
            EXPLAIN (ANALYZE TRUE) DELETE FROM t WHERE id=3";
        let cancel = CancellationToken::new();
        cancel.cancel();
        let profile = Profile {
            environment: Environment::Prod,
            ..Profile::default()
        };
        let warnings = guard::inspect(sql).unwrap();
        assert!(warnings.is_empty());
        let review = assess(&profile, None, sql, warnings, cancel).await;
        assert_eq!(
            review
                .warnings
                .iter()
                .map(|w| w.statement)
                .collect::<Vec<_>>(),
            [2, 4, 5, 6]
        );
        assert!(review.estimates.iter().all(|e| e.rows.is_none()));
    }

    #[test]
    fn write_targets_distinguish_plans_nested_writes_and_ddl() {
        let sql = "SELECT 1; UPDATE t SET x=0 WHERE id=1;
            EXPLAIN UPDATE t SET x=0;
            WITH old AS (DELETE FROM t RETURNING *) SELECT * FROM old;
            EXPLAIN ANALYZE UPDATE t SET x=0;
            INSERT INTO t(x) VALUES (4);
            TRUNCATE t; DROP TABLE t";
        let (targets, projected) = write_targets(&parse_for_audit(sql).unwrap());
        assert_eq!(targets, BTreeSet::from([2, 4, 5]));
        assert_eq!(
            projected.keys().copied().collect::<Vec<_>>(),
            [2, 4, 5, 6, 7, 8]
        );
        assert!(projected[&4].partial && projected[&5].partial);
        assert!(!projected[&2].partial && !projected[&6].partial);
    }

    #[test]
    fn small_updates_do_not_pollute_a_plain_explain_warning() {
        let sql = "UPDATE t SET x=0 WHERE id=1; DELETE FROM t WHERE id=2; EXPLAIN UPDATE t SET x=0";
        let estimates = [1, 1, 5000]
            .into_iter()
            .enumerate()
            .map(|(i, n)| Estimate {
                statement: i + 1,
                rows: Some(n),
                reason: None,
            })
            .collect();
        let review = classify(
            &Profile::default(),
            guard::inspect(sql).unwrap(),
            estimates,
            &BTreeSet::from([1, 2]),
        );
        assert_eq!(review.warnings.len(), 1);
        assert_eq!(review.warnings[0].code, "UPDATE_WITHOUT_WHERE");
        assert_eq!(review.estimates.len(), 1);
        assert_eq!(review.estimates[0].statement, 3);
        assert!(!review.require_transaction);
    }
}
