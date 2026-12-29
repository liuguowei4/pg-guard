//! Run against a disposable localhost cluster with PG_GUARD_TEST_PORT set.
use std::time::Duration;

use pg_core::{
    catalog::describe,
    diff::{apply, Edit},
    postgres::{browse, query, schema, test, QueryResult, Table},
    transaction, Profile,
};
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

fn password() -> Option<String> {
    std::env::var("PG_GUARD_TEST_PASSWORD").ok()
}
fn profile() -> Profile {
    Profile {
        host: "127.0.0.1".into(),
        port: std::env::var("PG_GUARD_TEST_PORT")
            .expect("Set PG_GUARD_TEST_PORT to a disposable PostgreSQL cluster")
            .parse()
            .unwrap(),
        user: "postgres".into(),
        database: "postgres".into(),
        tls: false,
        read_only: false,
        ..Default::default()
    }
}

async fn run(sql: &str, read_only: bool) -> Result<QueryResult, String> {
    query(
        &profile(),
        password().as_deref(),
        sql,
        read_only,
        CancellationToken::new(),
    )
    .await
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster"]
async fn query_bounds_native_values_and_read_only_mode() {
    test(&profile(), password().as_deref()).await.unwrap();
    let result = run(
        "SELECT current_setting('transaction_read_only'), NULL::text, true,
                ARRAY[1,2], 1234567890123456789::bigint, '{}'::jsonb",
        true,
    )
    .await
    .unwrap();
    assert_eq!(
        result.rows[0],
        [
            Some("on".into()),
            None,
            Some("t".into()),
            Some("{1,2}".into()),
            Some("1234567890123456789".into()),
            Some("{}".into()),
        ]
    );
    assert!(result.editable.is_none());
    assert!(run("SELECT 1; COMMIT; SELECT 2", true).await.is_err());
    let empty = run("SELECT 1 AS id WHERE false", true).await.unwrap();
    assert_eq!(empty.columns, ["id"]);
    assert!(empty.rows.is_empty());
    let large = run("SELECT generate_series(1,5001)", false).await.unwrap();
    assert!(large.truncated);
    assert_eq!(large.affected, 5001);
    assert_eq!(large.rows.len(), 5000);
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster"]
async fn long_select_receives_postgres_cancel() {
    let profile = profile();
    let token = CancellationToken::new();
    let secret = password();
    let pending = query(
        &profile,
        secret.as_deref(),
        "SELECT pg_sleep(15)",
        true,
        token.clone(),
    );
    let (result, ()) = tokio::join!(pending, async {
        sleep(Duration::from_millis(500)).await;
        token.cancel();
    });
    let error = result.unwrap_err();
    assert!(error.starts_with("57014"), "{error}");
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster"]
async fn cancelling_a_managed_batch_discards_earlier_writes_and_unlocks_rows() {
    let table = format!("public.cancel_{}", uuid::Uuid::new_v4().simple());
    run(
        &format!("CREATE TABLE {table}(n int); INSERT INTO {table} VALUES (1)"),
        false,
    )
    .await
    .unwrap();
    let profile = profile();
    let secret = password();
    let cancel = CancellationToken::new();
    let sql = format!("UPDATE {table} SET n=2; SELECT pg_sleep(15)");
    let pending = transaction::run(&profile, secret.as_deref(), &sql, cancel.clone());
    // Wait until PostgreSQL is inside the second statement, not just connected.
    let probe = format!(
        "SELECT 1 FROM pg_catalog.pg_stat_activity
         WHERE pid <> pg_backend_pid() AND query = '{sql}' AND wait_event = 'PgSleep'"
    );
    let (result, ()) = tokio::join!(pending, async {
        tokio::time::timeout(Duration::from_secs(8), async {
            while run(&probe, true).await.unwrap().rows.is_empty() {
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("The managed UPDATE never reached the following sleep");
        cancel.cancel();
    });
    assert!(matches!(result, Err(ref err) if err.contains("cancelled")));
    let check = format!("SET lock_timeout='4s'; SELECT n FROM {table} FOR UPDATE");
    let observed = run(&check, false).await.unwrap();
    assert_eq!(observed.rows[0][0].as_deref(), Some("1"));
    run(&format!("DROP TABLE {table}"), false).await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster"]
async fn dropped_reviews_ddl_rollback_and_deferred_commit_failure_leave_data_intact() {
    let table = format!("public.deferred_{}", uuid::Uuid::new_v4().simple());
    run(
        &format!(
            "CREATE TABLE {table}(n int UNIQUE DEFERRABLE INITIALLY DEFERRED);
                  INSERT INTO {table} VALUES (1)"
        ),
        false,
    )
    .await
    .unwrap();
    let pending = |sql: String| async move {
        let (results, review) = transaction::run(
            &profile(),
            password().as_deref(),
            &sql,
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert!(results.error.is_none(), "{:?}", results.error);
        review.unwrap()
    };
    // Simulate a window closing without a final IPC request.
    drop(pending(format!("UPDATE {table} SET n=2")).await);
    pending(format!("TRUNCATE {table}; DROP TABLE {table}"))
        .await
        .finish(false)
        .await
        .unwrap();
    // This INSERT is accepted initially, but the deferred constraint rejects COMMIT.
    let err = pending(format!("INSERT INTO {table} VALUES (1)"))
        .await
        .finish(true)
        .await
        .unwrap_err();
    assert!(
        matches!(err, transaction::FinishError::Rejected(ref message) if message.contains("23505")),
        "{err:?}"
    );
    let observed = run(&format!("SELECT n FROM {table}"), true).await.unwrap();
    assert_eq!(observed.rows, [vec![Some("1".into())]]);
    run(&format!("DROP TABLE {table}"), false).await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster"]
async fn relation_details_preserve_key_order_types_and_definitions() {
    let profile = Profile {
        read_only: true,
        ..profile()
    };
    let secret = password();
    let schema = format!("catalog_{}", uuid::Uuid::new_v4().simple());
    // Only the UUID-based schema is interpolated. The relation name needs quoting.
    run(
        &format!(
            r#"
        CREATE SCHEMA {schema};
        CREATE TABLE {schema}.sites (id integer PRIMARY KEY);
        CREATE TABLE {schema}."Order's lines" (
            id bigint GENERATED BY DEFAULT AS IDENTITY,
            obsolete text,
            site integer,
            label varchar(32) UNIQUE,
            price numeric(10,2) NOT NULL DEFAULT 12.34 CHECK (price > 0),
            total numeric GENERATED ALWAYS AS (price * 2) STORED,
            PRIMARY KEY (site, id) INCLUDE (price)
        );
        ALTER TABLE {schema}."Order's lines" DROP COLUMN obsolete;
        ALTER TABLE {schema}."Order's lines" ADD CONSTRAINT site_fk
            FOREIGN KEY (site) REFERENCES {schema}.sites(id) NOT VALID;
        COMMENT ON TABLE {schema}."Order's lines" IS 'Order items';
        COMMENT ON COLUMN {schema}."Order's lines".price IS 'Unit price';
        CREATE INDEX by_label ON {schema}."Order's lines" (lower(label)) WHERE label IS NOT NULL;
        CREATE VIEW {schema}.summary AS SELECT label, price FROM {schema}."Order's lines";
    "#
        ),
        false,
    )
    .await
    .unwrap();

    let mut table = Table {
        schema: schema.clone(),
        name: "Order's lines".into(),
    };
    let details = describe(&profile, secret.as_deref(), &table).await.unwrap();
    table.name = "summary".into();
    let view = describe(&profile, secret.as_deref(), &table).await.unwrap();
    run(&format!("DROP SCHEMA {schema} CASCADE"), false)
        .await
        .unwrap();
    assert!(describe(&profile, secret.as_deref(), &table).await.is_err());

    assert_eq!(details.comment.as_deref(), Some("Order items"));
    assert_eq!(details.primary_key, ["site", "id"]);
    let cols = &details.columns;
    assert_eq!(
        cols.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["id", "site", "label", "price", "total"]
    );
    assert_eq!(cols[0].identity.as_deref(), Some("BY DEFAULT"));
    assert_eq!(cols[2].data_type, "character varying(32)");
    assert!(!cols[2].not_null);
    assert!(cols[3].not_null);
    assert_eq!(cols[3].data_type, "numeric(10,2)");
    assert_eq!(cols[3].default_expression.as_deref(), Some("12.34"));
    assert_eq!(cols[3].comment.as_deref(), Some("Unit price"));
    assert!(cols[4].generated);
    assert!(cols[4]
        .default_expression
        .as_ref()
        .unwrap()
        .contains("price"));

    assert!(details
        .indexes
        .iter()
        .any(|i| i.primary && i.unique && i.valid));
    let index = details
        .indexes
        .iter()
        .find(|i| i.name == "by_label")
        .unwrap();
    assert_eq!(index.method, "btree");
    assert!(index.definition.contains("lower(") && index.definition.contains("WHERE"));
    for kind in ["PRIMARY KEY", "UNIQUE", "CHECK"] {
        assert!(details
            .constraints
            .iter()
            .any(|c| c.kind == kind && c.validated));
    }
    let fk = details
        .constraints
        .iter()
        .find(|c| c.name == "site_fk")
        .unwrap();
    assert_eq!(fk.kind, "FOREIGN KEY");
    assert!(!fk.validated);
    assert!(fk
        .definition
        .contains(&format!("REFERENCES {schema}.sites")));

    assert_eq!(view.columns.len(), 2);
    assert_eq!(view.columns[1].data_type, "numeric(10,2)");
    assert!(view.primary_key.is_empty() && view.indexes.is_empty() && view.constraints.is_empty());
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster"]
async fn trusted_browse_atomic_updates_and_rollback() {
    let profile = profile();
    let name = format!("draft_{}", uuid::Uuid::new_v4().simple());
    let table = Table {
        schema: "public".into(),
        name: name.clone(),
    };
    run(
        &format!(
            "CREATE TABLE public.{name} (
            id int, site text, label text, active bool, data jsonb,
            computed int GENERATED ALWAYS AS (id * 2) STORED,
            PRIMARY KEY (id,site) INCLUDE (label)
         );
         INSERT INTO public.{name} VALUES (1,'a','one',false,NULL),(2,'a','two',true,NULL)"
        ),
        false,
    )
    .await
    .unwrap();

    let objects = schema(&profile, password().as_deref()).await.unwrap();
    assert!(objects.iter().any(|o| o.kind == "table" && o.name == name));
    assert!(objects
        .iter()
        .any(|o| o.kind == "index" && o.parent.as_ref() == Some(&name)));
    let mutation = format!("UPDATE public.{name} SET label='oops' WHERE id=1");
    let denied = run(&mutation, true).await.unwrap_err();
    assert!(denied.starts_with("25006"), "{denied}");
    let grid = browse(
        &profile,
        password().as_deref(),
        &table,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let meta = grid.editable.as_ref().unwrap();
    assert_eq!(meta.primary_key, ["id", "site"]);
    assert_eq!(meta.writable, ["label", "active", "data"]);

    let edit = |id: &str, column: &str, value: Option<&str>| {
        let row = grid
            .rows
            .iter()
            .find(|row| row[0].as_deref() == Some(id))
            .unwrap();
        Edit {
            column: column.into(),
            value: value.map(str::to_owned),
            original: grid
                .columns
                .iter()
                .cloned()
                .zip(row.iter().cloned())
                .collect(),
        }
    };
    let first = edit("1", "label", Some("O'Reilly\\books"));
    let second = edit("2", "label", None);
    assert!(apply(
        &profile,
        password().as_deref(),
        &table,
        &["id".into()],
        std::slice::from_ref(&first)
    )
    .await
    .is_err());
    run(
        &format!("UPDATE public.{name} SET label='external' WHERE id=2"),
        false,
    )
    .await
    .unwrap();
    let stale = apply(
        &profile,
        password().as_deref(),
        &table,
        &meta.primary_key,
        &[first.clone(), second],
    )
    .await
    .unwrap_err();
    assert!(stale.contains("No edits committed"), "{stale}");

    // The first update was rolled back, so the same draft still matches row 1.
    let changes = [
        first,
        edit("1", "active", Some("true")),
        edit("1", "data", Some(r#"{"score":42}"#)),
    ];
    assert_eq!(
        apply(
            &profile,
            password().as_deref(),
            &table,
            &meta.primary_key,
            &changes
        )
        .await
        .unwrap(),
        1
    );
    let result = run(
        &format!("SELECT label, active, data FROM public.{name} ORDER BY id"),
        true,
    )
    .await
    .unwrap();
    run(&format!("DROP TABLE public.{name}"), false)
        .await
        .unwrap();
    assert_eq!(
        result.rows[0],
        [
            Some("O'Reilly\\books".into()),
            Some("t".into()),
            Some(r#"{"score": 42}"#.into())
        ]
    );
    assert_eq!(result.rows[1][0].as_deref(), Some("external"));
}
