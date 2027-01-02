use super::*;
use serde_json::{json, Value};
use tauri::{
    ipc::CallbackFn,
    test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY},
    webview::InvokeRequest,
    WebviewWindowBuilder,
};

fn window() -> impl Fn(&str, Value) -> Result<Value, Value> {
    let store = pg_core::Store::open(std::path::Path::new(":memory:")).unwrap();
    let app = register(mock_builder())
        .manage(Desktop::new(store))
        .build(mock_context(noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    move |cmd, args| {
        let _app = &app;
        get_ipc_response(
            &view,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "http://tauri.localhost".parse().unwrap(),
                body: args.into(),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|response| response.deserialize().unwrap())
    }
}

fn local() -> Value {
    json!({"id":"","name":"Test","group":"Examples","host":"127.0.0.1","port":5432,
        "user":"postgres","database":"postgres","environment":"Local","guard":true,
        "readOnly":false,"tls":false,"hasPassword":false})
}

#[test]
fn temp_writes_are_bound_to_one_connection_and_cannot_resume_stale_drafts() {
    let invoke = window();
    let mut profile = local();
    let save = |p: &Value| invoke("save_profile", json!({"profile":p})).unwrap();
    let other = save(&profile);
    let unlock =
        |id: &Value, minutes: u8| invoke("unlock_writes", json!({"id":id,"minutes":minutes}));
    assert!(unlock(&other["id"], 5).is_err());
    profile["environment"] = json!("Prod");
    let prod = save(&profile);
    let id = &prod["id"];
    assert!(unlock(id, 2).is_err());
    let grant = unlock(id, 15).unwrap()["token"].clone();
    let preview = |id: &Value, grant: &Value| {
        invoke(
            "preview_diff",
            json!({
                "id":id, "grant":grant, "table":{"schema":"public","name":"orders"}, "primaryKey":["id"],
                "edits":[{"column":"status","original":{"id":"1","status":"pending"},"value":"paid"}]
            }),
        )
    };
    assert!(preview(&other["id"], &grant).is_err());
    assert!(preview(id, &Value::Null).is_err());
    let draft = preview(id, &grant).unwrap();
    assert_eq!(draft["requiredTransaction"], true);
    invoke("lock_writes", json!({"id":id,"grant":grant})).unwrap();
    assert!(preview(id, &grant).is_err());
    let new = unlock(id, 5).unwrap()["token"].clone();
    assert!(invoke(
        "apply_diff",
        json!({"id":id,"grant":new,"record":true,"token":draft["token"]})
    )
    .is_err());
    save(&prod);
    assert_eq!(
        invoke("write_status", json!({"id":id,"grant":new})).unwrap(),
        0
    );
}

#[test]
#[ignore = "requires a disposable loopback PostgreSQL cluster and OS vault"]
fn prod_unlock_thresholds_and_review_across_editor_and_draft() {
    let invoke = window();
    let mut profile = local();
    profile["port"] = json!(std::env::var("PG_GUARD_TEST_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap());
    profile["database"] =
        json!(std::env::var("PG_GUARD_TEST_DATABASE").unwrap_or_else(|_| "postgres".into()));
    profile["thresholds"] = json!({"notice":1,"confirm":3,"transaction":6});
    let password = std::env::var("PG_GUARD_TEST_PASSWORD").ok();
    let save =
        |p: &Value| invoke("save_profile", json!({"profile":p,"password":password})).unwrap();
    let local_id = save(&profile)["id"].clone();
    profile["environment"] = json!("Prod");
    let prod = save(&profile);
    let id = &prod["id"];
    let table = format!("safety_{}", uuid::Uuid::new_v4().simple());
    let local_run =
        |sql: &str| invoke("run_query", json!({"id":local_id,"sql":sql,"record":false})).unwrap();
    let count_paid = || {
        local_run(&format!(
            "SELECT COUNT(*) FROM public.{table} WHERE status='paid'"
        ))["results"][0]["rows"][0][0]
            .clone()
    };
    let unlock = |minutes: u8| {
        invoke("unlock_writes", json!({"id":id,"minutes":minutes})).unwrap()["token"].clone()
    };
    let remaining = |g: &Value| {
        invoke("write_status", json!({"id":id,"grant":g}))
            .unwrap()
            .as_u64()
            .unwrap()
    };
    let run = |sql: &str, g: &Value, token: &Value| {
        invoke(
            "run_query",
            json!({"id":id,"grant":g,"sql":sql,"record":true,"transaction":false,"token":token}),
        )
    };
    let finish = |tx: &Value, commit: bool, rows: Option<u64>| {
        invoke(
            "finish_transaction",
            json!({
                "id":id,"token":tx["token"],"commit":commit,"acknowledgedRows":rows
            }),
        )
    };
    let history = || invoke("query_history", json!({"id":id})).unwrap();
    let observe = |tx: &Value| invoke("transaction_risk", json!({"id":id,"token":tx["token"]}));
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let setup = format!(
            "CREATE TABLE public.{table}(id int primary key, status text);
            INSERT INTO public.{table} SELECT i, 'pending' FROM generate_series(1,12) i;
            ANALYZE public.{table}"
        );
        assert_eq!(local_run(&setup)["status"], "complete");
        let update = format!("UPDATE public.{table} SET status='paid' WHERE id=1 RETURNING status");
        assert!(run(&update, &Value::Null, &Value::Null).is_err());
        let once = unlock(0);
        let read = run("SELECT 1", &once, &Value::Null).unwrap();
        assert!(read["transaction"].is_null());
        assert!(remaining(&once) > 0);
        assert!(run("BEGIN; SELECT 1; COMMIT", &once, &Value::Null).is_err());
        let before = history();
        let held = run(&update, &once, &Value::Null).unwrap();
        let tx = &held["transaction"];
        assert_eq!(held["results"][0]["rows"][0][0], "paid");
        assert_eq!(held["impact"][0]["estimated"], 1);
        assert_eq!(held["impact"][0]["actual"], 1);
        assert_eq!(held["impact"][0]["statement"], 1);
        assert_eq!(tx["affected"], 1);
        assert_eq!(tx["overLimit"], false);
        assert!(invoke(
            "transaction_risk",
            json!({"id":local_id,"token":tx["token"]})
        )
        .is_err());
        assert!(observe(&json!({"token":"stale"})).is_err());
        let identity = observe(tx).unwrap();
        assert!(identity["pid"].is_number());
        assert!(identity["transactionMs"].is_number());
        assert_eq!(identity["blockedPids"], json!([]));
        // The review holds this row. A second session must wait until rollback,
        // while a third, independent observation can still inspect the graph.
        let waiter_profile = pg_core::Profile {
            host: "127.0.0.1".into(),
            port: profile["port"].as_u64().unwrap() as u16,
            database: profile["database"].as_str().unwrap().into(),
            user: "postgres".into(),
            ..Default::default()
        };
        let secret = password.clone();
        let wait_sql = format!(
            "SET statement_timeout='12s'; SELECT status FROM public.{table} WHERE id=1 FOR UPDATE"
        );
        let waiter = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(pg_core::postgres::query(
                    &waiter_profile,
                    secret.as_deref(),
                    &wait_sql,
                    false,
                    tokio_util::sync::CancellationToken::new(),
                ))
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(7);
        let risk = loop {
            let risk = observe(tx).unwrap();
            if !risk["blockedPids"].as_array().unwrap().is_empty() {
                break risk;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "did not detect the waiter"
            );
            std::thread::sleep(std::time::Duration::from_millis(60));
        };
        assert_eq!(risk["pid"], identity["pid"]);
        assert_eq!(risk["blockedPids"].as_array().unwrap().len(), 1);
        let graph = invoke("database_activity", json!({"id":id})).unwrap();
        let sessions = graph["sessions"].as_array().unwrap();
        assert!(sessions.iter().all(|s| s["sql"].is_null()));
        let waiting = sessions
            .iter()
            .find(|s| s["pid"] == risk["blockedPids"][0])
            .unwrap();
        assert_eq!(waiting["waitType"], "Lock");
        assert!(waiting["blockers"]
            .as_array()
            .unwrap()
            .contains(&risk["pid"]));
        assert_eq!(history(), before);
        assert_eq!(finish(tx, false, None).unwrap(), "rolledBack");
        assert_eq!(
            waiter.join().unwrap().unwrap().rows[0][0].as_deref(),
            Some("pending")
        );
        assert!(observe(tx).is_err());
        assert_eq!(remaining(&once), 0);
        assert!(run(&update, &once, &Value::Null).is_err());
        assert_eq!(count_paid(), "0");
        assert_eq!(history(), before);

        let timed = unlock(5);
        // Planning sees no paid rows yet. The second write sees all 12 because
        // the first statement changed them in this very transaction.
        let changed = format!(
            "UPDATE public.{table} SET status='paid' WHERE id > 0;
            SELECT 42; UPDATE public.{table} SET status='checked' WHERE status='paid'"
        );
        let warning = run(&changed, &timed, &Value::Null).unwrap();
        assert_eq!(warning["status"], "warning");
        let preview = run(&changed, &timed, &warning["token"]).unwrap();
        let impacts = preview["impact"].as_array().unwrap();
        assert_eq!(impacts.len(), 2);
        assert_eq!(impacts[0]["statement"], 1);
        assert_eq!(impacts[0]["estimated"], 12);
        assert_eq!(impacts[0]["actual"], 12);
        assert_eq!(impacts[1]["statement"], 3);
        assert!(impacts[1]["estimated"].as_u64().unwrap() < 12);
        assert_eq!(impacts[1]["actual"], 12);
        assert_eq!(preview["transaction"]["affected"], 24);
        assert_eq!(
            finish(&preview["transaction"], false, None).unwrap(),
            "rolledBack"
        );
        assert_eq!(history(), before);
        let big = format!("UPDATE public.{table} SET status='paid' WHERE id > 0; SELECT 42");
        let warning = run(&big, &timed, &Value::Null).unwrap();
        assert_eq!(warning["status"], "warning");
        assert_eq!(warning["requiredTransaction"], true);
        assert_eq!(warning["warnings"][0]["code"], "ROW_TRANSACTION");
        assert_eq!(warning["estimates"][0]["rows"], 12);
        assert_eq!(count_paid(), "0");
        // A false checkbox cannot override the backend's Prod transaction rule.
        let held = run(&big, &timed, &warning["token"]).unwrap();
        assert_eq!(
            held["impact"][0]["estimated"],
            warning["estimates"][0]["rows"]
        );
        assert_eq!(held["impact"][0]["actual"], 12);
        let tx = &held["transaction"];
        assert_eq!(tx["affected"], 12);
        assert_eq!(tx["overLimit"], true);
        assert!(finish(tx, true, None).is_err());
        assert!(finish(tx, true, Some(11)).is_err());
        assert_eq!(finish(tx, true, Some(12)).unwrap(), "committed");
        assert!(remaining(&timed) > 0);
        assert_eq!(count_paid(), "12");
        assert_eq!(history()[0]["source"], "editor");
        assert_eq!(
            history().as_array().unwrap().len(),
            before.as_array().unwrap().len() + 1
        );

        let preview = invoke("preview_diff",json!({"id":id,"grant":timed,
            "table":{"schema":"public","name":table},"primaryKey":["id"],
            "edits":[{"column":"status","original":{"id":"1","status":"paid"},"value":"pending"}]
        })).unwrap();
        assert_eq!(preview["requiredTransaction"], true);
        assert_eq!(preview["rows"], 1);
        let held = invoke(
            "apply_diff",
            json!({"id":id,"grant":timed,"token":preview["token"],"record":true}),
        )
        .unwrap();
        assert_eq!(held["transaction"]["affected"], 1);
        assert!(observe(&held["transaction"]).unwrap()["pid"].is_number());
        assert_eq!(history()[0]["source"], "editor");
        assert_eq!(
            finish(&held["transaction"], true, None).unwrap(),
            "committed"
        );
        assert_eq!(count_paid(), "11");
        assert_eq!(history()[0]["source"], "draftDiff");
        assert_eq!(history()[0]["sql"], preview["sql"]);

        // An uncounted DDL command cannot hide a large, unestimated INSERT.
        let mixed = format!(
            "INSERT INTO public.{table} SELECT i,'paid' FROM generate_series(13,20) i;
            ALTER TABLE public.{table} ADD COLUMN checked boolean"
        );
        let review = run(&mixed, &timed, &Value::Null).unwrap();
        let held = run(&mixed, &timed, &review["token"]).unwrap();
        let tx = &held["transaction"];
        assert_eq!(tx["affected"], 8);
        assert_eq!(tx["partial"], true);
        assert_eq!(tx["overLimit"], true);
        assert!(finish(tx, true, None).is_err());
        assert_eq!(finish(tx, false, None).unwrap(), "rolledBack");
        assert_eq!(count_paid(), "11");

        let held = run(&update, &timed, &Value::Null).unwrap();
        invoke("lock_writes", json!({"id":id,"grant":timed})).unwrap();
        assert_eq!(remaining(&timed), 0);
        if let Ok(outcome) = finish(&held["transaction"], true, None) {
            assert_eq!(outcome, "expired");
        }
        assert_eq!(count_paid(), "11");
        let filtered = |n: i32| format!("DELETE FROM public.{table} WHERE id <= {n}");
        let medium = local_run(&filtered(5));
        assert_eq!(medium["warnings"][0]["code"], "ROW_CONFIRM");
        assert_eq!(medium["requiredTransaction"], false);
        let high = local_run(&filtered(12));
        assert_eq!(high["requiredTransaction"], true);
        assert!(invoke("run_query",json!({"id":local_id,"sql":filtered(12),"record":false,"token":high["token"],"transaction":false})).is_err());
        // Range selectivity on a tiny histogram is rounded by the planner.
        // Use two distinct primary-key lookups for the 2-row notification.
        let combined = local_run(&format!(
            "DELETE FROM public.{table} WHERE id IN (1,2); EXPLAIN DELETE FROM public.{table}"
        ));
        assert_eq!(combined["notices"][0]["statement"], 1);
        assert_eq!(combined["warnings"][0]["statement"], 2);
        let notice = local_run(&format!("DELETE FROM public.{table} WHERE id IN (1,2)"));
        assert_eq!(notice["notices"][0]["code"], "ROW_NOTICE", "{notice}");
        assert_eq!(notice["results"][0]["affected"], 2);
    }));
    let cleanup = format!("DROP TABLE IF EXISTS public.{table}");
    if let Ok(review) = invoke(
        "run_query",
        json!({"id":local_id,"sql":cleanup,"record":false}),
    ) {
        let _ = invoke(
            "run_query",
            json!({"id":local_id,"sql":cleanup,"record":false,"token":review["token"]}),
        );
    }
    let _ = invoke("delete_profile", json!({"id":id}));
    let _ = invoke("delete_profile", json!({"id":local_id}));
    if let Err(error) = outcome {
        std::panic::resume_unwind(error);
    }
}

#[test]
fn saved_policy_blocks_writes_before_network_access() {
    let invoke = window();
    let mut profile = local();
    profile["environment"] = json!("Prod");
    profile["guard"] = json!(false);
    let mut saved = invoke("save_profile", json!({"profile":profile,"password":null})).unwrap();
    assert_eq!(saved["readOnly"], true);
    assert_eq!(saved["guard"], true);
    // The flagged function also keeps this offline test out of any real
    // PostgreSQL service running on the developer's default port.
    let mut request =
        json!({"id":saved["id"],"sql":"DELETE FROM t RETURNING nextval('s')","record":true});
    let error = invoke("run_query", request.clone()).unwrap_err();
    assert!(error.as_str().unwrap().contains("Read-only"));
    let managed = json!({"id":saved["id"],"sql":"SELECT 1","record":true,"transaction":true});
    assert!(invoke("run_query", managed).is_err());
    saved["readOnly"] = json!(false);
    assert_eq!(
        invoke("save_profile", json!({"profile":saved})).unwrap()["readOnly"],
        true
    );
    assert!(invoke("run_query", request.clone()).is_err());
    let grant = invoke("unlock_writes", json!({"id":saved["id"],"minutes":5})).unwrap();
    request["grant"] = grant["token"].clone();
    let warning = invoke("run_query", request).unwrap();
    assert_eq!(warning["status"], "warning");
    assert_eq!(warning["requiredTransaction"], true);
    assert_eq!(warning["warnings"][0]["code"], "DELETE_WITHOUT_WHERE");
    assert_eq!(warning["warnings"][1]["code"], "SIDE_EFFECT");
    assert_eq!(warning["estimates"].as_array().unwrap().len(), 1);
    assert_eq!(warning["estimates"][0]["rows"], Value::Null);
    assert!(warning["token"].is_string());
    assert_eq!(
        invoke("query_history", json!({"id":saved["id"]})).unwrap(),
        json!([])
    );
}

#[test]
fn draft_previews_and_invalid_confirmations_leave_history_empty() {
    let invoke = window();
    let saved = invoke("save_profile", json!({"profile":local()})).unwrap();
    let id = &saved["id"];
    let preview = |value: &str| {
        invoke(
            "preview_diff",
            json!({"id":id, "table":{"schema":"public","name":"orders"}, "primaryKey":["id"],
                "edits":[{"column":"status","original":{"id":"1","status":"pending"},"value":value}]}),
        ).unwrap()
    };
    // Back to drafts and discard never send an apply command. A new review
    // supersedes the old one, even if a stale confirmation is submitted.
    let abandoned = preview("paid");
    assert_eq!(
        invoke("query_history", json!({"id":id})).unwrap(),
        json!([])
    );
    preview("shipped");
    let stale = json!({"id":id, "token":abandoned["token"], "record":true});
    assert!(invoke("apply_diff", stale)
        .unwrap_err()
        .as_str()
        .unwrap()
        .contains("expired"));
    assert_eq!(
        invoke("query_history", json!({"id":id})).unwrap(),
        json!([])
    );
}

#[test]
fn guard_checks_each_statement_in_a_replayed_order_diff() {
    let invoke = window();
    let saved = invoke("save_profile", json!({"profile":local()})).unwrap();
    let edits = ["1019", "1022"].map(|id| {
        json!({"column":"status","original":{"order_id":id,"status":"pending"},"value":"paid"})
    });
    let preview = invoke(
        "preview_diff",
        json!({"id":saved["id"], "table":{"schema":"public","name":"orders"},
               "primaryKey":["order_id"], "edits":edits}),
    )
    .unwrap();
    let sql = preview["sql"].as_str().unwrap();
    assert_eq!(sql.matches("UPDATE ONLY").count(), 2);
    let inspect = |batch: &str| invoke("inspect_sql", json!({"sql":batch})).unwrap();
    assert_eq!(inspect(sql), json!([]));

    // A safe preview must not mask unfiltered statements later in the same batch.
    let warnings = inspect(&format!(
        "{sql}\nUPDATE ONLY public.orders SET status = 'paid'; DELETE FROM ONLY public.orders;"
    ));
    assert_eq!(warnings.as_array().unwrap().len(), 2);
    assert_eq!(warnings[0]["statement"], 3);
    assert_eq!(warnings[0]["code"], "UPDATE_WITHOUT_WHERE");
    assert_eq!(warnings[1]["statement"], 4);
    assert_eq!(warnings[1]["code"], "DELETE_WITHOUT_WHERE");
}

#[test]
#[ignore = "requires a disposable loopback PostgreSQL cluster and OS vault"]
fn editor_to_draft_round_trip() {
    let invoke = window();
    let mut profile = local();
    profile["port"] = json!(std::env::var("PG_GUARD_TEST_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap());
    if let Ok(database) = std::env::var("PG_GUARD_TEST_DATABASE") {
        profile["database"] = json!(database);
    }
    let password = std::env::var("PG_GUARD_TEST_PASSWORD").ok();
    let body = json!({"profile":profile,"password":password});
    invoke("test_profile", body.clone()).unwrap();
    let saved = invoke("save_profile", body).unwrap();
    let id = &saved["id"];
    let table = format!("ipc_{}", uuid::Uuid::new_v4().simple());
    let run = |sql: &str| invoke("run_query", json!({"id":id,"sql":sql,"record":true}));
    let browse = || {
        invoke(
            "browse_table",
            json!({"id":id,"table":{"schema":"public","name":table},"index":false}),
        )
    };
    let history = || invoke("query_history", json!({"id":id})).unwrap();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let setup = format!(
            "CREATE TABLE public.{table}(id INT PRIMARY KEY, label TEXT);
            INSERT INTO public.{table} VALUES(1,'before'),(2,'other')"
        );
        run(&setup).unwrap();
        let initial = history();
        assert_eq!(initial.as_array().unwrap().len(), 1);
        assert_eq!(initial[0]["source"], "editor");
        assert_eq!(initial[0]["sql"], setup);
        let structure = invoke(
            "describe_relation",
            json!({"id":id,"table":{"schema":"public","name":table}}),
        )
        .unwrap();
        assert_eq!(structure["columns"][0]["dataType"], "integer");
        assert_eq!(structure["columns"][0]["notNull"], true);
        assert_eq!(structure["primaryKey"], json!(["id"]));
        assert_eq!(structure["indexes"][0]["primary"], true);
        assert!(structure["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["kind"] == "PRIMARY KEY"));
        assert_eq!(history(), initial);
        let rows = browse().unwrap();
        let metadata = &rows["editable"];
        let preview = |edits: Value| {
            invoke(
                "preview_diff",
                json!({"id":id,"table":metadata["table"],"primaryKey":metadata["primaryKey"],
                   "edits":edits}),
            )
            .unwrap()
        };
        let apply = |diff: &Value, record: bool| {
            invoke(
                "apply_diff",
                json!({"id":id,"token":diff["token"],"record":record}),
            )
        };
        let edit = |key: &str, old: &str, new: &str| json!({"column":"label","original":{"id":key,"label":old},"value":new});
        let label = |key: &str| {
            let grid = browse().unwrap();
            grid["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r[0] == key)
                .unwrap()[1]
                .clone()
        };

        let diff = preview(json!([
            edit("1", "before", "O'Brien"),
            edit("2", "other", "after")
        ]));
        assert_eq!(
            diff["sql"].as_str().unwrap().matches("UPDATE ONLY").count(),
            2
        );
        assert_eq!(label("1"), "before");
        assert_eq!(history(), initial);
        assert_eq!(apply(&diff, true).unwrap(), 2);
        assert!(apply(&diff, true).is_err());
        assert_eq!(label("1"), "O'Brien");
        assert_eq!(label("2"), "after");
        let committed = history();
        assert_eq!(committed.as_array().unwrap().len(), 2);
        assert_eq!(committed[0]["source"], "draftDiff");
        assert_eq!(committed[0]["success"], true);
        assert!(committed[0]["durationMs"].is_u64());
        assert_eq!(committed[0]["sql"], diff["sql"]);
        assert_eq!(committed[1], initial[0]);

        // Replay the exact saved SQL from the editor. Neither old value still matches.
        let replay = run(committed[0]["sql"].as_str().unwrap()).unwrap();
        assert_eq!(replay["status"], "complete");
        assert_eq!(replay["results"].as_array().unwrap().len(), 2);
        for result in replay["results"].as_array().unwrap() {
            assert_eq!(result["command"], "UPDATE");
            assert_eq!(result["affected"], 0);
        }
        let replayed = history();
        assert_eq!(replayed.as_array().unwrap().len(), 3);
        assert_eq!(replayed[0]["source"], "editor");
        assert_eq!(replayed[0]["success"], true);
        assert_eq!(replayed[0]["sql"], committed[0]["sql"]);
        assert_eq!(replayed[1], committed[0]);

        let unlogged = preview(json!([edit("1", "O'Brien", "private")]));
        assert_eq!(apply(&unlogged, false).unwrap(), 1);
        assert_eq!(label("1"), "private");
        invoke(
            "run_query",
            json!({"id":id,"sql":"SELECT 1","record":false}),
        )
        .unwrap();
        assert_eq!(history(), replayed);

        let stale = preview(json!([
            edit("1", "private", "rollback"),
            edit("2", "stale", "no")
        ]));
        assert!(apply(&stale, true)
            .unwrap_err()
            .as_str()
            .unwrap()
            .contains("No edits committed"));
        assert_eq!(label("1"), "private");
        let failed = history();
        assert_eq!(failed.as_array().unwrap().len(), 4);
        assert_eq!(failed[0]["source"], "draftDiff");
        assert_eq!(failed[0]["success"], false);
        assert_eq!(failed[0]["sql"], stale["sql"]);

        let index=invoke("browse_table",json!({"id":id,"table":{"schema":"public","name":format!("{table}_pkey")},"index":true})).unwrap();
        assert_eq!(index["rows"][0][1], table);
        assert_eq!(history(), failed);

        check_batch_results(&invoke, id, &table, committed[0]["sql"].as_str().unwrap());
        assert_eq!(label("1"), "private"); // The failed batch rolled back.
        check_managed_transactions(&invoke, &saved, &table);
    }));
    let drop_sql = format!("DROP TABLE IF EXISTS public.{table}");
    let warning = run(&drop_sql).unwrap();
    let dropped = invoke(
        "run_query",
        json!({"id":id,"sql":drop_sql,"record":false,"token":warning["token"]}),
    );
    invoke("delete_profile", json!({"id":id})).unwrap();
    let dropped = dropped.unwrap();
    assert_eq!(dropped["status"], "complete");
    assert_eq!(dropped["results"][0]["command"], "DROP");
    if let Err(e) = outcome {
        std::panic::resume_unwind(e);
    }
}

fn check_managed_transactions(
    invoke: &impl Fn(&str, Value) -> Result<Value, Value>,
    profile: &Value,
    table: &str,
) {
    let id = &profile["id"];
    let run = |sql: &str, transaction: bool, record: bool, token: &Value| {
        invoke(
            "run_query",
            json!({"id":id,"sql":sql,"transaction":transaction,"record":record,"token":token}),
        )
    };
    let finish = |token: &Value, commit: bool| {
        invoke(
            "finish_transaction",
            json!({"id":id,"token":token,"commit":commit}),
        )
    };
    let history = || invoke("query_history", json!({"id":id})).unwrap();
    // Each ordinary query gets a fresh session, independent of the managed one.
    let snapshot = || {
        let sql =
            format!("SELECT count(*), count(*) FILTER (WHERE label='managed') FROM public.{table}");
        run(&sql, false, false, &Value::Null).unwrap()["results"][0]["rows"][0].clone()
    };
    let before = history();
    let sql = format!(
        "UPDATE public.{table} SET label='managed';
         SELECT count(*) FROM public.{table} WHERE label='managed';
         DELETE FROM public.{table};"
    );
    assert!(run("BEGIN; SELECT 1; COMMIT", true, true, &Value::Null).is_err());
    let guarded = run(&sql, true, true, &Value::Null).unwrap();
    // A token from a transaction review must never authorize an immediate write.
    assert!(run(&sql, false, true, &guarded["token"]).is_err());

    // First opt into a transaction at review time, then request one from the start.
    for commit in [false, true] {
        let review = run(&sql, commit, true, &Value::Null).unwrap();
        assert_eq!(review["status"], "warning");
        assert_eq!(review["canTransact"], true);
        let estimates = review["estimates"].as_array().unwrap();
        assert_eq!(estimates.len(), 2);
        for (estimate, statement) in estimates.iter().zip([1, 3]) {
            assert_eq!(estimate["statement"], statement);
            assert!(estimate["rows"].is_u64(), "{estimate}");
        }
        assert_eq!(snapshot(), json!(["2", "0"]));
        assert_eq!(history(), before);

        let held = run(&sql, true, true, &review["token"]).unwrap();
        let tx = &held["transaction"];
        let token = &tx["token"];
        let checks = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_eq!(held["status"], "complete");
            assert_eq!(held["results"][0]["affected"], 2);
            assert_eq!(held["results"][1]["rows"], json!([["2"]]));
            assert_eq!(held["results"][2]["affected"], 2);
            assert!(tx["remainingMs"].as_u64().unwrap() > 0);
            assert!(finish(&review["token"], true).is_err());
            assert!(invoke(
                "finish_transaction",
                json!({"id":uuid::Uuid::new_v4().to_string(),"token":token,"commit":true}),
            )
            .is_err());
            assert!(run("SELECT 1", false, false, &Value::Null).is_err());
            assert!(invoke("save_profile", json!({"profile":profile})).is_err());
            let remaining = invoke("transaction_status", json!({"id":id,"token":token})).unwrap();
            assert!(remaining.as_u64().unwrap() > 0);
            assert_eq!(history(), before);
        }));
        // Release locks even if a check failed so the fixture can be dropped.
        let result = finish(token, commit && checks.is_ok());
        if let Err(error) = checks {
            std::panic::resume_unwind(error);
        }
        assert_eq!(
            result.unwrap(),
            if commit { "committed" } else { "rolledBack" }
        );
        assert!(finish(token, true).is_err());
        assert_eq!(snapshot(), json!([if commit { "0" } else { "2" }, "0"]));
        if !commit {
            assert_eq!(history(), before);
        }
    }
    let logged = history();
    assert_eq!(&logged.as_array().unwrap()[1..], before.as_array().unwrap());
    assert_eq!(logged[0]["source"], "editor");
    assert_eq!(logged[0]["sql"], sql);
    assert_eq!(logged[0]["success"], true);

    let insert = format!("INSERT INTO public.{table} VALUES (3, 'new')");
    let pending = run(&insert, true, false, &Value::Null).unwrap();
    assert_eq!(
        finish(&pending["transaction"]["token"], true).unwrap(),
        "committed"
    );
    let broken = format!("DELETE FROM public.{table} WHERE id=3; SELECT 1/0; SELECT 42;");
    let failed = run(&broken, true, false, &Value::Null).unwrap();
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["results"][0]["affected"], 1);
    assert_eq!(failed["failed"]["statement"], 2);
    assert_eq!(failed["skipped"][0]["statement"], 3);
    assert!(failed["transaction"].is_null());
    assert_eq!(snapshot(), json!(["1", "0"]));
    assert_eq!(history(), logged);

    // A managed Parse failure is reported against the exact statement even
    // when earlier ones contain non-ASCII text. Nothing has been executed.
    let invalid = format!("SELECT '测试;'; SELECT missing_column FROM public.{table}; SELECT 42;");
    let failed = run(&invalid, true, true, &Value::Null).unwrap();
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["results"], json!([]));
    assert_eq!(failed["failed"]["statement"], 2);
    assert_eq!(failed["skipped"][0]["statement"], 1);
    assert_eq!(failed["skipped"][1]["statement"], 3);
    assert!(failed["transaction"].is_null());
    let updated = history();
    assert_eq!(updated[0]["sql"], invalid);
    assert_eq!(updated[0]["success"], false);
    assert_eq!(
        &updated.as_array().unwrap()[1..],
        logged.as_array().unwrap()
    );

    // This write succeeds initially. Only the final COMMIT violates the constraint.
    let alter =
        format!("ALTER TABLE public.{table} ADD UNIQUE(label) DEFERRABLE INITIALLY DEFERRED");
    let review = run(&alter, false, false, &Value::Null).unwrap();
    let altered = run(&alter, false, false, &review["token"]).unwrap();
    assert_eq!(altered["results"][0]["command"], "ALTER");
    let duplicate = format!("INSERT INTO public.{table} VALUES (4, 'new')");
    let pending = run(&duplicate, true, true, &Value::Null).unwrap();
    assert_eq!(history(), updated);
    let rejection = finish(&pending["transaction"]["token"], true).unwrap();
    assert!(rejection["rejected"]
        .as_str()
        .unwrap()
        .starts_with("23505:"));
    assert_eq!(snapshot(), json!(["1", "0"]));
    let rejected = history();
    assert_eq!(rejected[0]["sql"], duplicate);
    assert_eq!(rejected[0]["success"], false);
    assert_eq!(
        &rejected.as_array().unwrap()[1..],
        updated.as_array().unwrap()
    );
}

fn check_batch_results(
    invoke: &impl Fn(&str, Value) -> Result<Value, Value>,
    id: &Value,
    table: &str,
    updates: &str,
) {
    let history = || invoke("query_history", json!({"id":id})).unwrap();
    let run = |sql: &str, record: bool, token: &Value| {
        invoke(
            "run_query",
            json!({"id":id, "sql":sql, "record":record, "token":token}),
        )
        .unwrap()
    };
    // This fixture has two Draft Diff updates separated by a blank line.
    // Repeated SELECTs must keep their own positions even when the text matches.
    let (first, second) = updates.split_once("\n\n").unwrap();
    let plan = format!("EXPLAIN UPDATE public.{table} SET label = 'test';");
    let invalid_plan = format!("EXPLAIN UPDATE public.{table} SET missing_column = 'test';");
    let select = ("SELECT", "SELECT 1/1;");
    let template = [
        select,
        select,
        ("UPDATE", first),
        ("UPDATE", second),
        ("EXPLAIN", plan.as_str()),
        select,
        ("SELECT", "SELECT 1;"),
        ("SELECT", "SELECT 2;"),
    ];
    for failure in std::iter::once(None).chain((1..=template.len()).map(Some)) {
        let mut statements = template;
        if let Some(n) = failure {
            statements[n - 1] = if n == 5 {
                ("EXPLAIN", invalid_plan.as_str())
            } else {
                ("SELECT", "SELECT 1/0;")
            };
        }
        let batch = statements.map(|(_, sql)| sql).join("\n");
        let before = history();
        let warning = run(&batch, true, &Value::Null);
        assert_eq!(warning["status"], "warning");
        assert_eq!(warning["warnings"].as_array().unwrap().len(), 1);
        assert_eq!(warning["warnings"][0]["statement"], 5);
        assert_eq!(warning["warnings"][0]["code"], "UPDATE_WITHOUT_WHERE");
        assert_eq!(history(), before);

        let outcome = run(&batch, true, &warning["token"]);
        check_ordered_results(&outcome, &statements, failure);
        let logged = history();
        assert_eq!(&logged.as_array().unwrap()[1..], before.as_array().unwrap());
        assert_eq!(logged[0]["sql"], batch);
        assert_eq!(logged[0]["source"], "editor");
        assert_eq!(logged[0]["success"], failure.is_none());
    }

    // Drop privileges inside this batch only. EXPLAIN checks DELETE permission
    // without executing the write or changing the cluster's grants.
    let denied = format!("EXPLAIN DELETE FROM public.{table};");
    let batch = format!("{updates}\nSET LOCAL ROLE pg_read_all_settings;\n{denied}\nSELECT 1;");
    let before = history();
    let warning = run(&batch, true, &Value::Null);
    assert_eq!(warning["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(warning["warnings"][0]["statement"], 4);
    assert_eq!(warning["warnings"][0]["code"], "DELETE_WITHOUT_WHERE");
    assert_eq!(history(), before);
    let outcome = run(&batch, true, &warning["token"]);
    assert_eq!(outcome["status"], "failed");
    assert!(outcome["error"].as_str().unwrap().starts_with("42501:"));
    assert_eq!(outcome["results"].as_array().unwrap().len(), 3);
    for index in 0..2 {
        assert_eq!(outcome["results"][index]["command"], "UPDATE");
        assert_eq!(outcome["results"][index]["affected"], 0);
    }
    assert_eq!(outcome["failed"]["sql"], denied);
    assert_eq!(outcome["skipped"][0]["sql"], "SELECT 1;");
    let logged = history();
    assert_eq!(&logged.as_array().unwrap()[1..], before.as_array().unwrap());
    assert_eq!(logged[0]["source"], "editor");
    assert_eq!(logged[0]["sql"], batch);
    assert_eq!(logged[0]["success"], false);
    let mixed = format!(
        "UPDATE public.{table} SET label = 'a;b' WHERE id = 2;
         UPDATE public.{table} SET label = 'missing' WHERE id = 3;
         SELECT id FROM public.{table} WHERE id = 3;
         SELECT label FROM public.{table} WHERE id = 2;"
    );
    let unlogged = run(&mixed, false, &Value::Null);
    let results = unlogged["results"].as_array().unwrap();
    assert_eq!(results.len(), 4);
    assert_eq!(results[0]["affected"], 1);
    assert_eq!(results[1]["affected"], 0);
    assert_eq!(results[2]["columns"], json!(["id"]));
    assert_eq!(results[2]["rows"], json!([]));
    assert_eq!(results[3]["rows"], json!([["a;b"]]));
    assert_eq!(history(), logged);

    // Only completed commands have results. Blank statements don't count,
    // and semicolons inside strings must not split a skipped statement.
    let change = format!("UPDATE public.{table} SET label = 'rollback' WHERE id = 1;");
    let sql = "SELECT $$a;b$$, 1 / 0;";
    let broken = format!("{change}\n{sql}\n;; SELECT 'x;y'; ; SELECT 42;");
    let partial = run(&broken, false, &Value::Null);
    assert_eq!(partial["results"].as_array().unwrap().len(), 1);
    assert_eq!(partial["results"][0]["affected"], 1);
    assert_eq!(
        partial["failed"],
        json!({"statement":2,"command":"SELECT","sql":sql})
    );
    assert_eq!(
        partial["skipped"],
        json!([
            {"statement":3,"command":"SELECT","sql":"SELECT 'x;y';"},
            {"statement":4,"command":"SELECT","sql":"SELECT 42;"}
        ])
    );

    // A syntax error in a later statement can precede every CommandComplete.
    // PostgreSQL positions are character based, even after multibyte text.
    let malformed = "SELECT '已支付;';\nSELEC 2; SELECT 3;";
    let warning = run(malformed, false, &Value::Null);
    assert_eq!(warning["status"], "warning");
    let syntax = run(malformed, false, &warning["token"]);
    assert_eq!(syntax["status"], "failed");
    assert_eq!(syntax["results"], json!([]));
    assert_eq!(syntax["failed"]["statement"], 2);
    assert_eq!(syntax["failed"]["sql"], "SELEC 2;");
    assert_eq!(
        syntax["skipped"],
        json!([
            {"statement":1,"command":null,"sql":"SELECT '已支付;';"},
            {"statement":3,"command":null,"sql":"SELECT 3;"}
        ])
    );
    assert!(syntax["error"].as_str().unwrap().starts_with("42601:"));
    assert_eq!(history(), logged);
}

fn check_ordered_results(outcome: &Value, statements: &[(&str, &str)], failure: Option<usize>) {
    let completed = outcome["results"].as_array().unwrap();
    assert_eq!(completed.len(), failure.map_or(statements.len(), |n| n - 1));
    for (result, &(command, sql)) in completed.iter().zip(statements) {
        assert_eq!(result["command"], command);
        match command {
            "UPDATE" => assert_eq!(result["affected"], 0),
            "EXPLAIN" => {
                assert_eq!(result["columns"], json!(["QUERY PLAN"]));
                assert!(!result["rows"].as_array().unwrap().is_empty());
            }
            "SELECT" => {
                let expected = if sql == "SELECT 2;" { "2" } else { "1" };
                assert_eq!(result["rows"], json!([[expected]]));
            }
            _ => unreachable!(),
        }
    }
    if let Some(n) = failure {
        assert_eq!(outcome["status"], "failed");
        let code = if n == 5 { "42703:" } else { "22012:" };
        assert!(outcome["error"].as_str().unwrap().starts_with(code));
        let source =
            |i: usize| json!({"statement":i+1, "command":statements[i].0, "sql":statements[i].1});
        assert_eq!(outcome["failed"], source(n - 1));
        let skipped = (n..statements.len()).map(source).collect();
        assert_eq!(outcome["skipped"], Value::Array(skipped));
    } else {
        assert_eq!(outcome["status"], "complete");
    }
}
