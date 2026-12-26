//! Run against a disposable localhost cluster with PG_GUARD_TEST_PORT set.
use std::time::Duration;

use pg_core::{
    diff::{apply, Edit},
    postgres::{browse, query, schema, test, QueryResult, Table},
    Profile,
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
