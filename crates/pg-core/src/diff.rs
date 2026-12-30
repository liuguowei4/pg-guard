//! Drafts contain data, never executable SQL. Render the same plan for the
//! preview and for parameterized execution under a fresh catalog check.
use std::{collections::BTreeMap, error::Error};

use bytes::BytesMut;
use serde::{Deserialize, Serialize};
use tokio_postgres::types::{to_sql_checked, Format, IsNull, ToSql, Type};
use tokio_postgres::Client;
use tokio_util::sync::CancellationToken;

use crate::{
    postgres::{db_error, editable, ident, Table},
    transaction::{FinishError, Transaction},
    Environment, Profile,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Edit {
    pub column: String,
    pub value: Option<String>,
    pub original: BTreeMap<String, Option<String>>,
}

// PostgreSQL's text input functions understand the same native types shown in
// the grid, including numeric, bytea, jsonb, arrays, enums and custom types.
#[derive(Debug)]
struct TextParam<'a>(Option<&'a str>);

impl ToSql for TextParam<'_> {
    fn to_sql(&self, _: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        match self.0 {
            Some(value) => {
                out.extend_from_slice(value.as_bytes());
                Ok(IsNull::No)
            }
            None => Ok(IsNull::Yes),
        }
    }

    fn accepts(_: &Type) -> bool {
        true
    }

    fn encode_format(&self, _: &Type) -> Format {
        Format::Text
    }

    to_sql_checked!();
}

#[derive(Clone, Copy)]
enum Mode {
    Preview,
    Bind,
}

struct Update<'a> {
    sql: String,
    params: Vec<TextParam<'a>>,
}

fn literal(value: Option<&str>) -> String {
    let Some(value) = value else {
        return "NULL".into();
    };
    let quoted = value.replace('\'', "''");
    if quoted.contains(['\\', '\n', '\r', '\t']) {
        let escaped = quoted
            .replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
            .replace('\t', "\\t");
        format!("E'{escaped}'")
    } else {
        format!("'{quoted}'")
    }
}

type Rows<'a> = BTreeMap<Vec<&'a str>, BTreeMap<&'a str, &'a Edit>>;

fn group_rows<'a>(primary_key: &[String], edits: &'a [Edit]) -> Result<Rows<'a>, String> {
    if primary_key.is_empty() || edits.is_empty() {
        return Err("A primary key and at least one edit are required".into());
    }
    // Sort by key for reproducible previews and consistent lock ordering.
    let mut rows = Rows::new();
    for edit in edits {
        if primary_key.contains(&edit.column) || !edit.original.contains_key(&edit.column) {
            return Err("Primary keys and missing columns cannot be edited".into());
        }
        let key = primary_key
            .iter()
            .map(|name| {
                edit.original
                    .get(name)
                    .and_then(Option::as_deref)
                    .ok_or("Missing primary key")
            })
            .collect::<Result<Vec<_>, _>>()?;
        if rows
            .entry(key)
            .or_default()
            .insert(&edit.column, edit)
            .is_some()
        {
            return Err("A cell appears twice in this draft".into());
        }
    }
    Ok(rows)
}

/// Thresholds count distinct primary keys, not changed cells.
pub fn row_count(primary_key: &[String], edits: &[Edit]) -> Result<u64, String> {
    Ok(group_rows(primary_key, edits)?.len() as u64)
}

pub fn requires_review(profile: &Profile, rows: u64) -> bool {
    profile.environment == Environment::Prod
        || (profile.guard && rows > profile.thresholds.transaction)
}

fn build<'a>(
    table: &Table,
    primary_key: &[String],
    edits: &'a [Edit],
    mode: Mode,
) -> Result<Vec<Update<'a>>, String> {
    let relation = table.qualified()?;
    let rows = group_rows(primary_key, edits)?;
    let mut updates = Vec::with_capacity(rows.len());
    for (key, changes) in rows {
        let mut params = Vec::new();
        let mut render = |value: Option<&'a str>| -> Result<String, String> {
            if value.is_some_and(|v| v.contains('\0')) {
                return Err("PostgreSQL text cannot contain a NUL byte".into());
            }
            Ok(match mode {
                Mode::Preview => literal(value),
                Mode::Bind => {
                    params.push(TextParam(value));
                    format!("${}", params.len())
                }
            })
        };
        let mut assignments = Vec::new();
        let mut predicates = Vec::new();
        for (name, edit) in &changes {
            assignments.push(format!(
                "{} = {}",
                ident(name)?,
                render(edit.value.as_deref())?
            ));
        }
        for (column, value) in primary_key.iter().zip(key) {
            predicates.push(format!("{} = {}", ident(column)?, render(Some(value))?));
        }
        for (name, edit) in changes {
            // %L invokes the same type output function as the grid, distinguishes
            // SQL NULL from the string 'NULL', and works on types without '='.
            let old = render(edit.original[name].as_deref())?;
            predicates.push(format!(
                "pg_catalog.format('%L', {}) COLLATE \"C\" = pg_catalog.quote_nullable({old}::text)",
                ident(name)?
            ));
        }
        let sql = format!(
            "UPDATE ONLY {relation}\nSET {}\nWHERE {};",
            assignments.join(",\n    "),
            predicates.join("\n  AND ")
        );
        updates.push(Update { sql, params });
    }
    Ok(updates)
}

pub fn preview(table: &Table, primary_key: &[String], edits: &[Edit]) -> Result<String, String> {
    let updates = build(table, primary_key, edits, Mode::Preview)?;
    Ok(updates
        .into_iter()
        .map(|u| u.sql)
        .collect::<Vec<_>>()
        .join("\n\n"))
}

/// Direct commit remains available for ordinary non-production drafts.
pub async fn apply(
    profile: &Profile,
    password: Option<&str>,
    table: &Table,
    primary_key: &[String],
    edits: &[Edit],
) -> Result<u64, String> {
    if requires_review(profile, row_count(primary_key, edits)?) {
        return Err("These edits require transaction review.".into());
    }
    let (count, tx) = stage(
        profile,
        password,
        table,
        primary_key,
        edits,
        CancellationToken::new(),
    )
    .await?;
    tx.finish(true).await.map_err(|err| match err {
        FinishError::Rejected(message) => message,
        FinishError::Unconfirmed(_) => {
            "Commit outcome unknown. Reload and verify before retrying.".to_owned()
        }
    })?;
    Ok(count)
}

/// Apply an authorized draft without committing. Only the resulting private
/// transaction can commit. Cancellation and conflicts discard the entire draft.
pub async fn stage(
    profile: &Profile,
    password: Option<&str>,
    table: &Table,
    primary_key: &[String],
    edits: &[Edit],
    cancel: CancellationToken,
) -> Result<(u64, Transaction), String> {
    let updates = build(table, primary_key, edits, Mode::Bind)?;
    let tx = Transaction::begin(profile, password, &cancel).await?;
    let operation = execute(tx.client(), table, primary_key, edits, &updates);
    if let Err(error) = tx.cancellable(&cancel, operation).await {
        let _ = tx.finish(false).await;
        return Err(error);
    }
    if cancel.is_cancelled() {
        let _ = tx.finish(false).await;
        return Err("Draft cancelled. No edits committed.".into());
    }
    Ok((updates.len() as u64, tx))
}

async fn execute(
    client: &Client,
    table: &Table,
    primary_key: &[String],
    edits: &[Edit],
    updates: &[Update<'_>],
) -> Result<(), String> {
    client
        .batch_execute(&format!(
            "SET LOCAL search_path = pg_catalog;
             SELECT pg_catalog.set_config(name, LEAST(NULLIF(setting::bigint, 0), 30000)::text, true)
             FROM pg_catalog.pg_settings WHERE name = 'statement_timeout';
             LOCK TABLE ONLY {} IN ROW EXCLUSIVE MODE",
            table.qualified()?
        ))
        .await
        .map_err(db_error)?;
    let metadata = editable(client, table)
        .await?
        .ok_or("This table is not editable. Refresh the grid.")?;
    if metadata.primary_key != primary_key
        || edits.iter().any(|e| !metadata.writable.contains(&e.column))
    {
        return Err("Primary key or writable columns changed. Refresh the grid.".into());
    }

    for update in updates {
        let params: Vec<&(dyn ToSql + Sync)> = update
            .params
            .iter()
            .map(|p| p as &(dyn ToSql + Sync))
            .collect();
        let count = client
            .execute(update.sql.as_str(), &params)
            .await
            .map_err(db_error)?;
        if count != 1 {
            return Err(
                "Row changed, missing or inaccessible. No edits committed. Refresh the grid."
                    .into(),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        Table {
            schema: "org".into(),
            name: "odd\"table".into(),
        }
    }

    fn edit(column: &str, value: Option<&str>) -> Edit {
        Edit {
            column: column.into(),
            value: value.map(String::from),
            original: BTreeMap::from([
                ("id".into(), Some("1".into())),
                ("site".into(), Some("uk".into())),
                ("name".into(), Some("O'Brien".into())),
                ("meta".into(), None),
            ]),
        }
    }

    #[test]
    fn preview_and_execution_share_grouping_keys_and_stale_checks() {
        let keys = ["site".into(), "id".into()];
        let changes = [
            edit("name", None),
            edit("meta", Some("'; DELETE FROM t; --")),
        ];
        let preview = preview(&table(), &keys, &changes).unwrap();
        assert_eq!(preview.matches("UPDATE ONLY").count(), 1);
        assert!(preview.contains("\"org\".\"odd\"\"table\""));
        assert!(preview.contains("\"meta\" = '''; DELETE FROM t; --'"));
        assert!(preview.contains("\"name\" = NULL"));
        assert!(preview.contains("\"site\" = 'uk'\n  AND \"id\" = '1'"));
        assert!(preview.contains("quote_nullable(NULL::text)"));
        assert!(preview.contains("quote_nullable('O''Brien'::text)"));

        let plan = build(&table(), &keys, &changes, Mode::Bind).unwrap();
        assert_eq!(plan.len(), 1);
        assert!(!plan[0].sql.contains("DELETE"));
        assert!(plan[0].sql.contains("\"site\" = $3\n  AND \"id\" = $4"));
        assert!(plan[0].sql.contains("quote_nullable($6::text)"));
        assert_eq!(plan[0].params[0].0, changes[1].value.as_deref());
        assert_eq!(plan[0].params[1].0, None);
    }

    #[test]
    fn impact_counts_changed_rows_by_the_entire_primary_key() {
        let keys = ["site".into(), "id".into()];
        let mut other = edit("name", Some("two"));
        other.original.insert("site".into(), Some("us".into()));
        let changes = [edit("name", Some("one")), edit("meta", Some("{}")), other];
        assert_eq!(row_count(&keys, &changes[..2]).unwrap(), 1);
        assert_eq!(row_count(&keys, &changes).unwrap(), 2);
        let guarded = Profile {
            guard: true,
            ..Profile::default()
        };
        assert!(!requires_review(&guarded, guarded.thresholds.transaction));
        assert!(requires_review(
            &guarded,
            guarded.thresholds.transaction + 1
        ));
        assert!(!requires_review(&Profile::default(), u64::MAX));
        assert!(row_count(&keys, &[changes[0].clone(), changes[0].clone()]).is_err());
    }

    #[tokio::test]
    async fn rejects_direct_prod_commits_and_read_only_staging_before_connecting() {
        let profile = Profile {
            environment: Environment::Prod,
            ..Profile::default()
        };
        let keys = ["id".into()];
        let edits = [edit("name", Some("one"))];
        let error = apply(&profile, None, &table(), &keys, &edits)
            .await
            .unwrap_err();
        assert!(error.contains("transaction review"));
        let read_only = Profile {
            read_only: true,
            ..profile
        };
        let result = stage(
            &read_only,
            None,
            &table(),
            &keys,
            &edits,
            CancellationToken::new(),
        )
        .await;
        assert!(matches!(result, Err(error) if error.contains("Read-only")));
    }

    #[tokio::test]
    #[ignore = "requires a disposable loopback PostgreSQL cluster"]
    async fn staged_prod_edit_is_private_until_review_and_can_be_rolled_back() {
        let profile = Profile {
            environment: Environment::Prod,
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
        let observer = crate::postgres::connect(&profile, password.as_deref())
            .await
            .unwrap();
        let table = Table {
            schema: "public".into(),
            name: format!("diff_review_{}", uuid::Uuid::new_v4().simple()),
        };
        let name = table.qualified().unwrap();
        observer
            .client
            .batch_execute(&format!(
                "CREATE TABLE {name} (id integer PRIMARY KEY, name text, meta jsonb);
                 INSERT INTO {name} VALUES (1, 'O''Brien', NULL);"
            ))
            .await
            .unwrap();
        let select = format!("SELECT name, meta IS NULL FROM {name}");
        let keys = ["id".into()];
        let edits = [edit("name", Some("paid")), edit("meta", Some("42"))];
        for commit in [false, true] {
            let (count, tx) = stage(
                &profile,
                password.as_deref(),
                &table,
                &keys,
                &edits,
                CancellationToken::new(),
            )
            .await
            .unwrap();
            assert_eq!(count, 1);
            let before = observer.client.query_one(&select, &[]).await.unwrap();
            assert_eq!(before.get::<_, &str>(0), "O'Brien");
            assert!(before.get::<_, bool>(1));
            tx.finish(commit).await.unwrap();
            let after = observer.client.query_one(&select, &[]).await.unwrap();
            assert_eq!(
                after.get::<_, &str>(0),
                if commit { "paid" } else { "O'Brien" }
            );
            assert_eq!(after.get::<_, bool>(1), !commit);
        }
        observer
            .client
            .batch_execute(&format!("DROP TABLE {name}"))
            .await
            .unwrap();
    }

    #[test]
    fn rejects_missing_keys_duplicate_cells_and_key_changes() {
        let keys = ["id".into()];
        let change = edit("name", Some("updated"));
        let edits = std::slice::from_ref(&change);
        assert!(preview(&table(), &[], edits).is_err());
        assert!(preview(&table(), &["other".into()], edits).is_err());
        assert!(preview(&table(), &keys, &[edit("id", None)]).is_err());
        assert!(preview(&table(), &keys, &[change.clone(), change]).is_err());
        assert!(preview(&table(), &keys, &[edit("name", Some("\0"))]).is_err());
    }

    #[test]
    fn distinguishes_null_empty_and_backslash_literals() {
        assert_eq!(literal(None), "NULL");
        assert_eq!(literal(Some("NULL")), "'NULL'");
        assert_eq!(literal(Some("")), "''");
        assert_eq!(literal(Some("a\\b\n'c")), r"E'a\\b\n''c'");
    }
}
