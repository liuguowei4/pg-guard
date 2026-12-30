//! Best-effort estimates are advisory. Never use a row count to grant approval.
use crate::{
    guard::{parse_for_audit, statement_ranges, Warning},
    postgres::connect,
    Profile,
};
use serde::Serialize;
use serde_json::Value;
use sqlparser::{
    ast::{CascadeOption, DescribeAlias, ObjectType, SetExpr, Statement},
    dialect::PostgreSqlDialect,
    tokenizer::{Token, Tokenizer},
};
use std::{collections::BTreeSet, time::Duration};
use tokio::time::timeout;
use tokio_postgres::Client;
use tokio_util::sync::CancellationToken;

const MAX_PROBES: usize = 16;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    pub statement: usize,
    pub rows: Option<u64>,
    pub reason: Option<String>,
}

pub fn unavailable(warnings: &[Warning]) -> Vec<Estimate> {
    unavailable_for(warnings, &BTreeSet::new())
}

fn unavailable_for(warnings: &[Warning], writes: &BTreeSet<usize>) -> Vec<Estimate> {
    warnings
        .iter()
        .map(|warning| warning.statement)
        .chain(writes.iter().copied())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|statement| Estimate {
            statement,
            rows: None,
            reason: Some("No reliable row estimate is available.".into()),
        })
        .collect()
}

enum Probe<'a> {
    Plan(&'a str),
    Explain(&'a str),
    Table(String),
}

// WITH ... UPDATE is represented as a Query wrapping the write.
pub(crate) fn outer_statement(stmt: &Statement) -> &Statement {
    if let Statement::Query(query) = stmt {
        if let SetExpr::Update(dml)
        | SetExpr::Delete(dml)
        | SetExpr::Merge(dml)
        | SetExpr::Insert(dml) = &*query.body
        {
            return dml;
        }
    }
    stmt
}

fn dml(stmt: &Statement) -> bool {
    matches!(
        outer_statement(stmt),
        Statement::Update { .. } | Statement::Delete(_) | Statement::Merge { .. }
    )
}

// Skip leading comments without accidentally stripping an EXPLAIN inside one.
fn plain_explain_body(source: &str) -> Option<&str> {
    let first = Tokenizer::new(&PostgreSqlDialect {}, source)
        .tokenize_with_location()
        .ok()?
        .into_iter()
        .find(|t| !matches!(t.token, Token::Whitespace(_)))?;
    let start = first.span.start;
    let offset: usize = source
        .split_inclusive('\n')
        .take(start.line as usize - 1)
        .map(str::len)
        .sum();
    let line = source.get(offset..)?;
    let (keyword, body) =
        line[line.char_indices().nth(start.column as usize - 1)?.0..].split_at_checked(7)?;
    keyword.eq_ignore_ascii_case("EXPLAIN").then_some(body)
}

fn probe<'a>(stmt: &Statement, source: &'a str) -> Option<Probe<'a>> {
    match stmt {
        stmt if dml(stmt) => Some(Probe::Plan(source)),
        // Do not forward user-supplied EXPLAIN options, especially ANALYZE.
        Statement::Explain {
            describe_alias: DescribeAlias::Explain,
            statement,
            analyze: false,
            verbose: false,
            query_plan: false,
            estimate: false,
            options: None,
            format: None,
        } if dml(statement) => plain_explain_body(source).map(Probe::Explain),
        Statement::Truncate {
            table_names,
            cascade: None | Some(CascadeOption::Restrict),
            ..
        } if table_names.len() == 1 => Some(Probe::Table(table_names[0].name.to_string())),
        Statement::Drop {
            object_type: ObjectType::Table,
            names,
            cascade: false,
            ..
        } if names.len() == 1 => Some(Probe::Table(names[0].to_string())),
        _ => None,
    }
}

// ModifyTable estimates the number of rows returned (often zero). Its
// input estimates the rows visited by the write. Never add grandchildren,
// InitPlans or SubPlans, which would double-count or include unrelated work.
fn plan_rows(json: &Value) -> Option<u64> {
    // A SELECT over a writable CTE can put the only ModifyTable under a
    // read node. Multiple writers cannot be attributed to a single target.
    fn find_writer<'a>(node: &'a Value, found: &mut Option<&'a Value>) -> Option<()> {
        if node["Node Type"] == "ModifyTable" && found.replace(node).is_some() {
            return None;
        }
        if let Some(children) = node["Plans"].as_array() {
            for child in children {
                find_writer(child, found)?;
            }
        }
        Some(())
    }
    let [item] = json.as_array()?.as_slice() else {
        return None;
    };
    let mut writer = None;
    find_writer(&item["Plan"], &mut writer)?;
    let plan = writer?;
    if !matches!(plan["Operation"].as_str()?, "Update" | "Delete" | "Merge") {
        return None;
    }
    let children = plan["Plans"].as_array()?;
    let mut inputs = children.iter().filter(|node| {
        matches!(
            node["Parent Relationship"].as_str(),
            Some("Outer" | "Member")
        )
    });
    let first = inputs.next()?["Plan Rows"].as_u64()?;
    inputs.try_fold(first, |n, child| {
        n.checked_add(child["Plan Rows"].as_u64()?)
    })
}

impl Probe<'_> {
    async fn rows(&self, client: &Client) -> Option<u64> {
        match self {
            Self::Plan(source) | Self::Explain(source) => {
                // The extended protocol rejects multiple commands even if the
                // local tokenizer disagrees with PostgreSQL on statement ends.
                let sql = format!("EXPLAIN (FORMAT JSON) {source}");
                let row = client.query_one(&sql, &[]).await.ok()?;
                plan_rows(&row.try_get(0).ok()?)
            }
            Self::Table(name) => {
                // Never execute DDL or scan the table. Skip unknown statistics
                // and parents whose child rows would be missing from reltuples.
                let row = client
                    .query_one(
                        "SELECT reltuples::bigint FROM pg_catalog.pg_class
                     WHERE oid = pg_catalog.to_regclass($1)
                       AND relkind = 'r' AND NOT relhassubclass AND reltuples >= 0",
                        &[name],
                    )
                    .await
                    .ok()?;
                u64::try_from(row.try_get::<_, i64>(0).ok()?).ok()
            }
        }
    }
}

pub async fn estimate(
    profile: &Profile,
    password: Option<&str>,
    sql: &str,
    warnings: &[Warning],
    cancel: CancellationToken,
) -> Vec<Estimate> {
    let statements = parse_for_audit(sql).unwrap_or_default();
    estimate_for(
        profile,
        password,
        sql,
        warnings,
        &statements,
        &BTreeSet::new(),
        cancel,
    )
    .await
}

/// Share the same session, probe count and timeout between syntax warnings
/// and row thresholds. An UPDATE flagged by both is planned only once.
pub(crate) async fn estimate_for(
    profile: &Profile,
    password: Option<&str>,
    sql: &str,
    warnings: &[Warning],
    statements: &[Statement],
    writes: &BTreeSet<usize>,
    cancel: CancellationToken,
) -> Vec<Estimate> {
    let mut estimates = unavailable_for(warnings, writes);
    if estimates.is_empty() || cancel.is_cancelled() {
        return estimates;
    }
    let ranges = statement_ranges(sql);
    if ranges.len() != statements.len() {
        return estimates;
    }
    let unsafe_functions: BTreeSet<_> = warnings
        .iter()
        .filter(|w| w.code == "SIDE_EFFECT")
        .map(|w| w.statement)
        .collect();
    let requests: Vec<_> = estimates
        .iter_mut()
        .filter_map(|item| {
            if unsafe_functions.contains(&item.statement) {
                return None;
            }
            let i = item.statement.checked_sub(1)?;
            let stmt = statements.get(i)?;
            let source = &sql[ranges[i].clone()];
            let method = probe(stmt, source).or_else(|| {
                (writes.contains(&item.statement) && matches!(stmt, Statement::Query(_)))
                    .then_some(Probe::Plan(source))
            })?;
            Some((item, method))
        })
        .take(MAX_PROBES)
        .collect();
    if requests.is_empty() {
        return estimates;
    }
    let inspect = async {
        let Ok(session) = connect(profile, password).await else {
            return;
        };
        let client = &session.client;
        for (item, method) in requests {
            // One short transaction per statement: a permission failure cannot
            // poison later estimates and locks are released between previews.
            if client
                .batch_execute(
                    "BEGIN READ ONLY; SET LOCAL lock_timeout = '250ms';
                 SET LOCAL statement_timeout = '750ms'",
                )
                .await
                .is_err()
            {
                return;
            }
            let rows = method.rows(client).await;
            if client.batch_execute("ROLLBACK").await.is_err() {
                return;
            }
            if let Some(n) = rows {
                item.rows = Some(n);
                item.reason = match method {
                    Probe::Plan(_)
                        if matches!(
                            outer_statement(&statements[item.statement - 1]),
                            Statement::Merge { .. }
                        ) =>
                    {
                        Some("Candidate rows. MERGE may skip some of them.".into())
                    }
                    Probe::Plan(_) => None,
                    Probe::Explain(_) => {
                        Some("Plan only. Plain EXPLAIN does not run the write.".into())
                    }
                    Probe::Table(_) => Some("Table statistics may be out of date.".into()),
                };
            }
        }
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => {}
        _ = timeout(Duration::from_secs(3), inspect) => {}
    }
    estimates
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn estimate_modify_input_instead_of_returned_rows() {
        let mut json = json!([{ "Plan": {
            "Node Type": "ModifyTable", "Operation": "Update", "Plan Rows": 0,
            "Plans": [
                {"Parent Relationship": "InitPlan", "Plan Rows": 42},
                {"Parent Relationship": "Outer", "Plan Rows": 120,
                 "Plans": [{"Plan Rows": 17}]},
                {"Parent Relationship": "SubPlan", "Plan Rows": 999}
            ]
        }}]);
        assert_eq!(plan_rows(&json), Some(120));
        json[0]["Plan"]["Plans"][0]["Node Type"] = json!("ModifyTable");
        assert_eq!(plan_rows(&json), None);
        json[0]["Plan"]["Plans"][0]["Node Type"] = json!("Result");
        json[0]["Plan"]["Operation"] = json!("Merge");
        json[0]["Plan"]["Plan Rows"] = json!(120);
        assert_eq!(plan_rows(&json), Some(120));
        json[0]["Plan"]["Plans"][1]["Plan Rows"] = Value::Null;
        assert_eq!(plan_rows(&json), None);
        assert_eq!(plan_rows(&json!([])), None);
        assert_eq!(plan_rows(&json!([{"Plan": {"Node Type": "Result"}}])), None);
    }

    #[test]
    fn no_options_or_cascades_are_ever_replayed() {
        let probe_for = |sql: &'static str| {
            let stmts = parse_for_audit(sql).unwrap();
            probe(&stmts[0], sql)
        };
        assert!(matches!(
            probe_for("-- EXPLAIN\r\n /* 中文 */ EXPLAIN DELETE FROM t"),
            Some(Probe::Explain(" DELETE FROM t"))
        ));
        assert!(matches!(
            probe_for("eXpLaIn UPDATE ONLY t SET x=1"),
            Some(Probe::Explain(" UPDATE ONLY t SET x=1"))
        ));
        for sql in [
            "EXPLAIN ANALYZE DELETE FROM t",
            "EXPLAIN (ANALYZE TRUE) DELETE FROM t",
            "EXPLAIN (FORMAT JSON) UPDATE t SET x=1",
            "TRUNCATE t, other",
            "TRUNCATE t CASCADE",
            "DROP TABLE t CASCADE",
            "DROP VIEW t",
            "ALTER TABLE t DROP COLUMN x",
        ] {
            assert!(probe_for(sql).is_none(), "{sql}");
        }
    }

    #[tokio::test]
    async fn cancellation_and_repeated_warnings_keep_distinct_unknowns() {
        let sql = "SELECT 1; UPDATE t SET n=nextval('seq'); DELETE FROM t";
        let warnings = crate::guard::inspect(sql).unwrap();
        assert_eq!(warnings.len(), 3);
        let token = CancellationToken::new();
        token.cancel();
        let items = estimate(&Profile::default(), None, sql, &warnings, token).await;
        assert_eq!(
            items.iter().map(|i| i.statement).collect::<Vec<_>>(),
            [2, 3]
        );
        assert!(items.iter().all(|i| i.rows.is_none() && i.reason.is_some()));
    }
}
