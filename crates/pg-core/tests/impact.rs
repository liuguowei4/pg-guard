//! Run only against the disposable PostgreSQL instance started by test-postgres.ps1.
use pg_core::{guard, impact, postgres, thresholds, Profile, RowThresholds};
use tokio_util::sync::CancellationToken;

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster"]
async fn estimate_warnings_in_place_without_executing_the_batch() {
    let profile = Profile {
        host: "127.0.0.1".into(),
        port: std::env::var("PG_GUARD_TEST_PORT")
            .unwrap()
            .parse()
            .unwrap(),
        user: "postgres".into(),
        database: "postgres".into(),
        tls: false,
        read_only: false,
        ..Default::default()
    };
    let password = std::env::var("PG_GUARD_TEST_PASSWORD").ok();
    let password = password.as_deref();
    let table = format!(r#"public."impact;{}""#, uuid::Uuid::new_v4().simple());
    let setup = format!(
        "CREATE TABLE {table} (id int PRIMARY KEY, label text);
         INSERT INTO {table} SELECT n, 'original' FROM generate_series(1,17) n;
         ANALYZE {table}"
    );
    postgres::query(&profile, password, &setup, false, CancellationToken::new())
        .await
        .unwrap();
    let sql = format!(
        "SELECT ';';
         UPDATE ONLY {table} SET label='other;value';
         DELETE FROM public.nonexistent_impact_target;
         DELETE FROM {table} WHERE TRUE RETURNING id;
         EXPLAIN UPDATE {table} SET id=0;
         EXPLAIN (ANALYZE TRUE) DELETE FROM {table};
         TRUNCATE TABLE {table};
         DROP TABLE {table};
         TRUNCATE TABLE {table} CASCADE;
         WITH v AS (SELECT 'edited' AS label) UPDATE {table} SET label=(SELECT label FROM v);
         WITH removed AS (DELETE FROM {table} RETURNING id) UPDATE {table} SET label='new';"
    );
    let warnings = guard::inspect(&sql).unwrap();
    let estimates = impact::estimate(
        &profile,
        password,
        &sql,
        &warnings,
        CancellationToken::new(),
    )
    .await;
    let filtered = format!(
        "UPDATE ONLY {table} SET label='changed' WHERE id > 0;
         WITH old AS (DELETE FROM {table} WHERE id > 0 RETURNING id) SELECT * FROM old;
         EXPLAIN DELETE FROM {table} WHERE id > 0"
    );
    let guarded = Profile {
        guard: true,
        thresholds: RowThresholds {
            notice: 1,
            confirm: 5,
            transaction: 20,
        },
        ..profile.clone()
    };
    let review = thresholds::assess(
        &guarded,
        password,
        &filtered,
        guard::inspect(&filtered).unwrap(),
        CancellationToken::new(),
    )
    .await;
    let check = format!("SELECT count(*) FROM {table} WHERE label='original'");
    let observed =
        postgres::query(&profile, password, &check, true, CancellationToken::new()).await;
    let cleanup = format!("DROP TABLE IF EXISTS {table}");
    postgres::query(
        &profile,
        password,
        &cleanup,
        false,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(observed.unwrap().rows[0][0].as_deref(), Some("17"));
    // Each estimate exceeds five, but only the combined estimate exceeds
    // twenty. EXPLAIN does not contribute any writes to the batch.
    assert_eq!(review.estimates.len(), 2);
    for (item, statement) in review.estimates.iter().zip([1, 2]) {
        assert_eq!(item.statement, statement);
        assert!(matches!(item.rows, Some(11..=20)), "{item:?}");
    }
    assert!(review.require_transaction);
    assert_eq!(
        review
            .warnings
            .iter()
            .map(|w| w.code.as_str())
            .collect::<Vec<_>>(),
        ["ROW_CONFIRM", "ROW_CONFIRM", "ROW_TRANSACTION"]
    );
    let counts = estimates
        .iter()
        .map(|i| (i.statement, i.rows))
        .collect::<Vec<_>>();
    assert_eq!(
        counts,
        [
            (2, Some(17)),
            (3, None),
            (4, Some(17)),
            (5, Some(17)),
            (6, None),
            (7, Some(17)),
            (8, Some(17)),
            (9, None),
            (10, Some(17)),
            (11, None),
        ],
        "{estimates:?}"
    );
    assert!(estimates[3]
        .reason
        .as_deref()
        .unwrap()
        .contains("Plan only"));
}
