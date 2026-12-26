//! Lazy Explorer metadata. This path never selects from the inspected relation.
use serde::Serialize;
use tokio_postgres::{
    types::{ToSql, Type},
    Error, IsolationLevel, Transaction,
};

use crate::{
    postgres::{connect, db_error, Table},
    Profile,
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationDetails {
    pub comment: Option<String>,
    pub columns: Vec<ColumnInfo>,
    pub primary_key: Vec<String>,
    pub indexes: Vec<IndexInfo>,
    pub constraints: Vec<ConstraintInfo>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub not_null: bool,
    pub default_expression: Option<String>,
    pub identity: Option<String>,
    pub generated: bool,
    pub comment: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct IndexInfo {
    pub name: String,
    pub method: String,
    pub primary: bool,
    pub unique: bool,
    pub valid: bool,
    pub definition: String,
}

#[derive(Debug, Serialize)]
pub struct ConstraintInfo {
    pub name: String,
    pub kind: String,
    pub definition: String,
    pub validated: bool,
}

// Read key order from the index, excluding INCLUDE columns. Physical column
// order (used for grid display) can differ from the primary key declaration.
const RELATION: &str = "
    SELECT c.oid, obj_description(c.oid, 'pg_class'),
           ARRAY(SELECT a.attname::text
                   FROM pg_index i
                   CROSS JOIN LATERAL unnest(i.indkey) WITH ORDINALITY k(num, pos)
                   JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.num
                  WHERE i.indrelid = c.oid AND i.indisprimary
                    AND k.pos <= i.indnkeyatts AND NOT a.attisdropped
                  ORDER BY k.pos)
      FROM pg_class c
      JOIN pg_namespace ns ON ns.oid = c.relnamespace
     WHERE ns.nspname = $1 AND c.relname = $2
       AND c.relkind IN ('r','p','f','v','m')
       AND ns.nspname <> 'information_schema' AND ns.nspname !~ '^pg_'
       AND has_schema_privilege(ns.oid, 'USAGE')";

const COLUMNS: &str = "
    SELECT a.attname, format_type(a.atttypid, a.atttypmod),
           a.attnotnull OR t.typnotnull,
           pg_get_expr(d.adbin, d.adrelid),
           CASE a.attidentity WHEN 'a' THEN 'ALWAYS' WHEN 'd' THEN 'BY DEFAULT' END,
           a.attgenerated <> '', col_description(a.attrelid, a.attnum)
      FROM pg_attribute a
      JOIN pg_type t ON t.oid = a.atttypid
      LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
     WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped
     ORDER BY a.attnum";

const INDEXES: &str = "
    SELECT c.relname, am.amname, i.indisprimary, i.indisunique, i.indisvalid,
           pg_get_indexdef(i.indexrelid)
      FROM pg_index i
      JOIN pg_class c ON c.oid = i.indexrelid
      JOIN pg_am am ON am.oid = c.relam
     WHERE i.indrelid = $1
     ORDER BY i.indisprimary DESC, c.relname";

const CONSTRAINTS: &str = "
    SELECT conname,
           CASE contype WHEN 'p' THEN 'PRIMARY KEY' WHEN 'f' THEN 'FOREIGN KEY'
                        WHEN 'u' THEN 'UNIQUE' WHEN 'c' THEN 'CHECK'
                        WHEN 'x' THEN 'EXCLUDE' WHEN 'n' THEN 'NOT NULL'
                        WHEN 't' THEN 'TRIGGER' ELSE contype::text END,
           pg_get_constraintdef(oid), convalidated
      FROM pg_constraint
     WHERE conrelid = $1
     ORDER BY (contype = 'p') DESC, conname";

pub async fn describe(
    profile: &Profile,
    password: Option<&str>,
    table: &Table,
) -> Result<RelationDetails, String> {
    // Reject identifiers that PostgreSQL's name type would truncate.
    table.qualified()?;
    let mut session = connect(profile, password).await?;
    let tx = session
        .client
        .build_transaction()
        .isolation_level(IsolationLevel::RepeatableRead)
        .read_only(true)
        .start()
        .await
        .map_err(db_error)?;
    tx.batch_execute(
        "SET LOCAL search_path = pg_catalog;
         SET LOCAL lock_timeout = '5s';
         SET LOCAL statement_timeout = '15s'",
    )
    .await
    .map_err(db_error)?;
    let details = read_details(&tx, table).await.map_err(db_error)?;
    tx.rollback().await.map_err(db_error)?;
    details.ok_or_else(|| "Table or view not found or inaccessible. Refresh Explorer.".into())
}

async fn read_details(
    tx: &Transaction<'_>,
    table: &Table,
) -> Result<Option<RelationDetails>, Error> {
    let Some(relation) = tx
        .query_typed_opt(
            RELATION,
            &[(&table.schema, Type::NAME), (&table.name, Type::NAME)],
        )
        .await?
    else {
        return Ok(None);
    };

    // Pipeline the independent reads over the same session and catalog snapshot.
    let oid: u32 = relation.try_get(0)?;
    let params: &[(&(dyn ToSql + Sync), Type)] = &[(&oid, Type::OID)];
    let (columns, indexes, constraints) = tokio::try_join!(
        tx.query_typed(COLUMNS, params),
        tx.query_typed(INDEXES, params),
        tx.query_typed(CONSTRAINTS, params),
    )?;
    Ok(Some(RelationDetails {
        comment: relation.try_get(1)?,
        primary_key: relation.try_get(2)?,
        columns: columns
            .iter()
            .map(|row| {
                Ok(ColumnInfo {
                    name: row.try_get(0)?,
                    data_type: row.try_get(1)?,
                    not_null: row.try_get(2)?,
                    default_expression: row.try_get(3)?,
                    identity: row.try_get(4)?,
                    generated: row.try_get(5)?,
                    comment: row.try_get(6)?,
                })
            })
            .collect::<Result<_, Error>>()?,
        indexes: indexes
            .iter()
            .map(|row| {
                Ok(IndexInfo {
                    name: row.try_get(0)?,
                    method: row.try_get(1)?,
                    primary: row.try_get(2)?,
                    unique: row.try_get(3)?,
                    valid: row.try_get(4)?,
                    definition: row.try_get(5)?,
                })
            })
            .collect::<Result<_, Error>>()?,
        constraints: constraints
            .iter()
            .map(|row| {
                Ok(ConstraintInfo {
                    name: row.try_get(0)?,
                    kind: row.try_get(1)?,
                    definition: row.try_get(2)?,
                    validated: row.try_get(3)?,
                })
            })
            .collect::<Result<_, Error>>()?,
    }))
}
