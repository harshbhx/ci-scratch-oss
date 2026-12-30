mod data_compare_support;

use data_compare_support::*;
use serde_json::json;
use sqlx::Executor;

const TABLE: &str = "CREATE TABLE node (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES node(id), name TEXT)";

#[tokio::test]
async fn probe_sqlite_self_reference() {
    tabularis_lib::drivers::registry::register_driver(
        tabularis_lib::drivers::sqlite::SqliteDriver::new(),
    )
    .await;
    let cases = [
        ("remove-subtree", "(1,NULL,'root')", "(1,NULL,'root'),(2,1,'a'),(3,2,'b')"),
        ("move-under-new", "(1,NULL,'root'),(2,3,'a'),(3,1,'new')", "(1,NULL,'root'),(2,1,'a')"),
        ("move-away-then-delete", "(1,NULL,'root'),(3,1,'a')", "(1,NULL,'root'),(2,1,'old'),(3,2,'a')"),
    ];
    for (name, source, target) in cases {
        let dir = tempfile::tempdir().unwrap();
        let left = sqlite_params(dir.path().join("left"));
        let right = sqlite_params(dir.path().join("right"));
        for (file, rows, params) in [("left", source, &left), ("right", target, &right)] {
            std::fs::File::create(dir.path().join(file)).unwrap();
            let fill = format!("PRAGMA defer_foreign_keys=ON; BEGIN; {TABLE}; INSERT INTO node VALUES {rows}; COMMIT");
            sqlite_execute(params, &fill).await;
        }
        let harness = Harness::new(
            vec![saved("left", left.clone()), saved("right", right.clone())],
            |_| {},
        );
        let (a, b) = (Side::new("left", "node"), Side::new("right", "node"));
        let (result, reference) = harness.compare(&a, &b, &json!({})).await;
        let script = harness.script(&reference).await;
        println!("PROBE sqlite {name}: {:?}", result.counts);
        println!("PROBE sqlite {name}: warnings {:?} left_out {}", result.warnings, script.left_out);
        println!("PROBE sqlite {name}: script\n{}", script.sql);
        let pool = tabularis_lib::pool_manager::get_sqlite_pool(&right).await.unwrap();
        let mut connection = pool.acquire().await.unwrap();
        let outcome = (&mut *connection).execute(sqlx::raw_sql(&script.sql)).await;
        println!("PROBE sqlite {name}: run -> {:?}", outcome.map(|_| "ok"));
        let _ = (&mut *connection).execute(sqlx::raw_sql("ROLLBACK")).await;
    }
}

/// The script one statement at a time, going on after an error, as "Run all" does.
#[tokio::test]
async fn probe_sqlite_run_all() {
    tabularis_lib::drivers::registry::register_driver(
        tabularis_lib::drivers::sqlite::SqliteDriver::new(),
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let left = sqlite_params(dir.path().join("left"));
    let right = sqlite_params(dir.path().join("right"));
    for (file, rows, params) in [
        ("left", "(1,NULL,'root'),(3,1,'a')", &left),
        ("right", "(1,NULL,'root'),(2,1,'old'),(3,2,'a')", &right),
    ] {
        std::fs::File::create(dir.path().join(file)).unwrap();
        sqlite_execute(params, &format!("{TABLE}; INSERT INTO node VALUES {rows}")).await;
    }
    let harness = Harness::new(
        vec![saved("left", left.clone()), saved("right", right.clone())],
        |_| {},
    );
    let (a, b) = (Side::new("left", "node"), Side::new("right", "node"));
    let (_, reference) = harness.compare(&a, &b, &json!({})).await;
    let script = harness.script(&reference).await;
    let pool = tabularis_lib::pool_manager::get_sqlite_pool(&right).await.unwrap();
    let mut connection = pool.acquire().await.unwrap();
    for statement in script.sql.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let outcome = (&mut *connection).execute(sqlx::raw_sql(statement)).await;
        println!("PROBE runall {statement:?} -> {:?}", outcome.map(|_| "ok"));
    }
    let rows: Vec<(i64, Option<i64>, String)> =
        sqlx::query_as("SELECT id, parent_id, name FROM node ORDER BY id")
            .fetch_all(&mut *connection)
            .await
            .unwrap();
    println!("PROBE runall target after: {rows:?}");
}
