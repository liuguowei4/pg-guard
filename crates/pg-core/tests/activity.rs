//! Real locks, session visibility and transaction identity in a disposable cluster.
use pg_core::{activity, transaction, Profile};
use std::time::Duration;
use tokio::time::{sleep, timeout};
use tokio_postgres::{Client, Config, NoTls};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn admin() -> (Profile, Option<String>) {
    let profile = Profile {
        host: "127.0.0.1".into(),
        port: std::env::var("PG_GUARD_TEST_PORT")
            .expect("Set PG_GUARD_TEST_PORT to a disposable PostgreSQL cluster")
            .parse()
            .unwrap(),
        user: "postgres".into(),
        database: "postgres".into(),
        ..Default::default()
    };
    (profile, std::env::var("PG_GUARD_TEST_PASSWORD").ok())
}

async fn client(profile: &Profile, password: Option<&str>) -> (Client, i32) {
    let mut config = Config::new();
    config
        .host(&profile.host)
        .port(profile.port)
        .user(&profile.user)
        .dbname(&profile.database)
        .application_name("PG Guard activity test");
    if let Some(secret) = password {
        config.password(secret);
    }
    let (db, driver) = config.connect(NoTls).await.unwrap();
    tokio::spawn(async move { driver.await.unwrap() });
    db.batch_execute("SET lock_timeout = '20s'").await.unwrap();
    let pid = db
        .query_one("SELECT pg_backend_pid()", &[])
        .await
        .unwrap()
        .get(0);
    (db, pid)
}

async fn hold(profile: &Profile, password: Option<&str>, sql: &str) -> transaction::Transaction {
    let (batch, held) = transaction::run(profile, password, sql, CancellationToken::new())
        .await
        .unwrap();
    assert!(batch.error.is_none(), "{:?}", batch.error);
    held.unwrap()
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster"]
async fn observes_two_lock_edges_and_only_direct_risk_without_touching_the_review() {
    let (profile, secret) = admin();
    let password = secret.as_deref();
    let table = format!("public.activity_{}", Uuid::new_v4().simple());
    let (b, pid_b) = client(&profile, password).await;
    let (c, pid_c) = client(&profile, password).await;
    b.batch_execute(&format!(
        "CREATE TABLE {table}(id int PRIMARY KEY, n int);
                           INSERT INTO {table} VALUES(1, 0), (2, 0)"
    ))
    .await
    .unwrap();
    let first = format!("UPDATE {table} SET n = n + 1 WHERE id = 1");
    let second = format!("UPDATE {table} SET n = n + 1 WHERE id = 2");
    let a = hold(&profile, password, &first).await;
    let id_a = a.identity().unwrap();
    // A holds row 1. B already holds row 2 before B and C start waiting.
    b.batch_execute(&format!("BEGIN; {second}")).await.unwrap();
    let observer = Profile {
        read_only: true,
        ..profile
    };
    let wait_a = format!("{first}; ROLLBACK");
    let wait_b = format!("BEGIN; {second}; ROLLBACK");
    let (b_result, c_result, ()) =
        tokio::join!(b.batch_execute(&wait_a), c.batch_execute(&wait_b), async {
            timeout(Duration::from_secs(10), async {
                loop {
                    let sample = activity::snapshot(&observer, password, false)
                        .await
                        .unwrap();
                    assert!(sample.sessions.iter().all(|s| s.sql.is_none()));
                    let edge = |from, to| {
                        sample.sessions.iter().any(|s| {
                            s.pid == from
                                && s.wait_type.as_deref() == Some("Lock")
                                && s.blockers.contains(&to)
                        })
                    };
                    if edge(pid_b, id_a.pid) && edge(pid_c, pid_b) {
                        break;
                    }
                    sleep(Duration::from_millis(60)).await;
                }
            })
            .await
            .expect("C -> B -> A never observed");
            let sample = activity::snapshot(&observer, password, true).await.unwrap();
            let waiter = sample.sessions.iter().find(|s| s.pid == pid_b).unwrap();
            assert_eq!(waiter.sql.as_deref(), Some(wait_a.as_str()));
            assert!(waiter.query_ms.is_some());
            assert_eq!(waiter.blockers, [id_a.pid]);
            let owner = sample.sessions.iter().find(|s| s.pid == id_a.pid).unwrap();
            assert_eq!(owner.state.as_deref(), Some("idle in transaction"));
            assert!(owner.query_ms.is_none());
            let risk = activity::risk(&observer, password, id_a).await.unwrap();
            assert_eq!(risk.blocked_pids, [pid_b]);
            assert!(risk.transaction_ms.is_some());
            assert!(!risk.limited);
            // A matching PID without the same xact_start is not this review.
            let mut reused = id_a;
            reused.pid = pid_c;
            assert!(activity::risk(&observer, password, reused).await.is_err());
            a.finish(false).await.unwrap();
        });
    b_result.unwrap();
    c_result.unwrap();
    assert!(activity::risk(&observer, password, id_a).await.is_err());
    let sample = activity::snapshot(&observer, password, false)
        .await
        .unwrap();
    assert!(sample
        .sessions
        .iter()
        .filter(|s| [pid_b, pid_c].contains(&s.pid))
        .all(|s| s.blockers.is_empty()));
    b.batch_execute(&format!("DROP TABLE {table}"))
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL cluster"]
async fn limited_privileges_never_expose_other_sql_or_report_a_verified_zero() {
    let (admin, secret) = admin();
    let (db, admin_pid) = client(&admin, secret.as_deref()).await;
    let role = format!("observer_{}", Uuid::new_v4().simple());
    let secret = Uuid::new_v4().simple().to_string();
    db.batch_execute(&format!("CREATE ROLE {role} LOGIN PASSWORD '{secret}'"))
        .await
        .unwrap();
    db.batch_execute("SELECT 'private admin query'")
        .await
        .unwrap();
    let profile = Profile {
        user: role.clone(),
        ..admin
    };
    let review = hold(&profile, Some(&secret), "SELECT 1").await;
    let sample = activity::snapshot(&profile, Some(&secret), true)
        .await
        .unwrap();
    let hidden = sample.sessions.iter().find(|s| s.pid == admin_pid).unwrap();
    assert!(sample.limited);
    assert!(hidden.state.is_none());
    assert!(hidden.sql.is_none());
    let risk = activity::risk(&profile, Some(&secret), review.identity().unwrap())
        .await
        .unwrap();
    assert!(risk.blocked_pids.is_empty());
    assert!(risk.limited);
    review.finish(false).await.unwrap();
    db.batch_execute(&format!("DROP ROLE {role}"))
        .await
        .unwrap();
}
