//! Research probe: what a connection carries from one action to the next.
//! The "editor" runs statements the way the SQL editor does (tab sessions for
//! MySQL, the driver's execute_query for SQLite); the "grid" uses the same
//! application calls the data grid's save uses. Results are read over separate
//! raw connections. Assertions state what a user would expect.

use serde_json::{json, Value};
use sqlx::mysql::{MySqlConnectOptions, MySqlSslMode};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Connection, Executor, MySqlConnection, Row, SqliteConnection};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tabularis_lib::application::records;
use tabularis_lib::drivers::driver_trait::{DatabaseDriver, QuerySession};
use tabularis_lib::drivers::mysql::{self, tab_session};
use tabularis_lib::drivers::sqlite;
use tabularis_lib::models::{ConnectionParams, ConnectionsFile, DatabaseSelection, SavedConnection};
use tabularis_lib::pool_manager::close_pools_for_connection_id;
use tabularis_lib::runtime::events::NoopRuntimeEvents;
use tabularis_lib::runtime::paths::FixedRuntimePaths;
use tabularis_lib::runtime::RuntimeContext;

struct NoSecrets;
impl tabularis_lib::runtime::secrets::RuntimeSecrets for NoSecrets {
    fn get(&self, _a: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&self, _a: &str, _v: &str) -> Result<(), String> {
        Ok(())
    }
    fn delete(&self, _a: &str) -> Result<(), String> {
        Ok(())
    }
}

fn runtime(dir: &Path, id: &str, params: &ConnectionParams) -> RuntimeContext {
    let runtime = RuntimeContext::new(
        Arc::new(FixedRuntimePaths::new(dir.to_path_buf(), dir.to_path_buf())),
        Arc::new(NoopRuntimeEvents),
        Arc::new(NoSecrets),
    );
    let mut saved = params.clone();
    saved.connection_id = None;
    let file = ConnectionsFile {
        connections: vec![SavedConnection {
            managed_by: None,
            id: id.to_string(),
            name: id.to_string(),
            params: saved,
            plugin_secret_keys: Vec::new(),
            group_id: None,
            sort_order: None,
            detect_json_in_text_columns: None,
            appearance: None,
            tag_ids: Default::default(),
            environment: None,
            managed: Default::default(),
        }],
        ..Default::default()
    };
    tabularis_lib::persistence::save_connections_file(&runtime.paths.connections_file(), &file)
        .expect("save connections");
    runtime
}

fn map(pairs: &[(&str, Value)]) -> HashMap<String, Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

// ---------------------------------------------------------------- MySQL

struct My {
    admin: MySqlConnection,
    params: ConnectionParams,
    rt: RuntimeContext,
    id: String,
    a: String,
    b: String,
    _dir: tempfile::TempDir,
}

/// Two databases with the same tables; the connection is on `a`.
async fn my(tag: &str) -> My {
    tabularis_lib::drivers::registry::register_driver(mysql::MysqlDriver::new()).await;
    let opts = MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(3306)
        .username("root")
        .password("root")
        .ssl_mode(MySqlSslMode::Required);
    let mut admin = MySqlConnection::connect_with(&opts).await.expect("connect mysql");
    let (a, b) = (format!("{tag}_a"), format!("{tag}_b"));
    for db in [&a, &b] {
        let setup = format!(
            "CREATE DATABASE {db}; \
             CREATE TABLE {db}.t (id INT PRIMARY KEY, name VARCHAR(40)); \
             INSERT INTO {db}.t VALUES (1, 'row of {db}'); \
             CREATE TABLE {db}.child (id INT PRIMARY KEY, t_id INT, \
               FOREIGN KEY (t_id) REFERENCES {db}.t(id)); \
             INSERT INTO {db}.child VALUES (10, 1)"
        );
        admin.execute(sqlx::raw_sql(&setup)).await.expect("setup");
    }
    let id = format!("conn-{tag}");
    let params = ConnectionParams {
        driver: "mysql".into(),
        host: Some("127.0.0.1".into()),
        port: Some(3306),
        username: Some("root".into()),
        password: Some("root".into()),
        database: DatabaseSelection::Single(a.clone()),
        ssl_mode: Some("required".into()),
        connection_id: Some(id.clone()),
        ..Default::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let rt = runtime(dir.path(), &id, &params);
    My { admin, params, rt, id, a, b, _dir: dir }
}

impl My {
    /// One Run in an editor tab (auto-commit).
    async fn editor(&self, tab: &str, sql: &str) -> Result<Vec<Vec<Value>>, String> {
        let tab = format!("{}-{tab}", self.id);
        let out = tab_session::execute_query_in_session(
            &self.params,
            sql,
            None,
            1,
            None,
            Some(QuerySession::auto_commit(&tab)),
        )
        .await;
        match out {
            Ok((result, in_tx)) => {
                println!("  editor[{tab}] `{sql}` -> rows={:?} in_transaction={in_tx}", result.rows);
                Ok(result.rows)
            }
            Err(e) => {
                println!("  editor[{tab}] `{sql}` -> ERROR {e}");
                Err(e)
            }
        }
    }

    async fn where_am_i(&self, tab: &str) {
        let _ = self.editor(tab, "SELECT CONNECTION_ID(), DATABASE()").await;
    }

    async fn grid_delete(&self, table: &str, id: i64) -> Result<u64, String> {
        let out = records::delete_record(
            &self.rt, None, &self.id, table.into(), map(&[("id", json!(id))]), None, None,
        )
        .await;
        println!("  grid delete_record({table}, id={id}) -> {out:?}");
        out
    }

    async fn names(&mut self, db: &str) -> Vec<String> {
        let rows = self
            .admin
            .fetch_all(sqlx::raw_sql(&format!(
                "SELECT CONCAT(id, ':', name) FROM {db}.t ORDER BY id"
            )))
            .await
            .expect("read");
        rows.iter().map(|r| r.try_get_unchecked::<String, _>(0).unwrap()).collect()
    }

    async fn report(&mut self) -> (Vec<String>, Vec<String>) {
        let (a, b) = (self.a.clone(), self.b.clone());
        let (ra, rb) = (self.names(&a).await, self.names(&b).await);
        println!("  SERVER {a}.t = {ra:?}");
        println!("  SERVER {b}.t = {rb:?}");
        (ra, rb)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn my_control_grid_delete_hits_the_connections_database() {
    let mut f = my("ctl_del").await;
    f.editor("console", "SELECT 1").await.unwrap();
    f.where_am_i("console").await;
    f.grid_delete("child", 10).await.unwrap();
    assert_eq!(f.grid_delete("t", 1).await, Ok(1));
    let (a, b) = f.report().await;
    assert!(a.is_empty(), "a row should be deleted: {a:?}");
    assert_eq!(b.len(), 1, "other database untouched");
}

#[tokio::test(flavor = "multi_thread")]
async fn my_use_in_editor_then_grid_delete() {
    let mut f = my("use_del").await;
    f.editor("table-tab", "SELECT id, name FROM t").await.unwrap();
    f.editor("console", &format!("USE {}", f.b)).await.unwrap();
    f.where_am_i("another-tab").await;
    f.editor("another-tab", "SELECT id, name FROM t").await.unwrap();
    // Foreign keys: remove the child in both so only the database matters.
    let setup = format!("DELETE FROM {}.child; DELETE FROM {}.child", f.a, f.b);
    f.admin.execute(sqlx::raw_sql(&setup)).await.unwrap();
    f.grid_delete("t", 1).await.ok();
    let (a, b) = f.report().await;
    assert_eq!(b.len(), 1, "the grid of database a deleted the row of database b");
    assert!(a.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn my_use_in_editor_then_grid_update_and_insert() {
    let mut f = my("use_upd").await;
    f.editor("console", &format!("USE {}", f.b)).await.unwrap();
    let updated = records::update_record(
        &f.rt, None, &f.id, "t".into(), map(&[("id", json!(1))]), "name".into(),
        json!("edited in the grid"), None, None, None,
    )
    .await;
    println!("  grid update_record -> {updated:?}");
    let inserted = records::insert_record(
        &f.rt, None, &f.id, "t".into(),
        map(&[("id", json!(2)), ("name", json!("new grid row"))]), None, None,
    )
    .await;
    println!("  grid insert_record -> {inserted:?}");
    let (a, b) = f.report().await;
    assert!(b.len() == 1 && !b[0].contains("edited"), "b was written: {b:?}");
    assert_eq!(a.len(), 2, "a should hold the edit and the new row: {a:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn my_use_inside_a_run_all_script_then_grid_delete() {
    let mut f = my("use_batch").await;
    let queries = vec![format!("USE {}", f.b), "SELECT COUNT(*) FROM t".to_string()];
    let tab = format!("{}-console", f.id);
    let (results, _) = tab_session::execute_batch_in_session(
        &f.params, &queries, None, 1, None, Some(QuerySession::auto_commit(&tab)), None,
    )
    .await
    .unwrap();
    println!("  batch errors: {:?}", results.iter().map(|r| r.error.clone()).collect::<Vec<_>>());
    let setup = format!("DELETE FROM {}.child; DELETE FROM {}.child", f.a, f.b);
    f.admin.execute(sqlx::raw_sql(&setup)).await.unwrap();
    f.grid_delete("t", 1).await.ok();
    let (_, b) = f.report().await;
    assert_eq!(b.len(), 1, "row of b deleted through a's grid");
}

/// The desktop app pings every 30 s with `USE <primary>`: does one ping heal it?
#[tokio::test(flavor = "multi_thread")]
async fn my_use_then_one_health_ping_then_grid_delete() {
    let mut f = my("use_ping").await;
    f.editor("console", &format!("USE {}", f.b)).await.unwrap();
    mysql::MysqlDriver::new().ping(&f.params).await.expect("ping");
    let setup = format!("DELETE FROM {}.child; DELETE FROM {}.child", f.a, f.b);
    f.admin.execute(sqlx::raw_sql(&setup)).await.unwrap();
    f.grid_delete("t", 1).await.ok();
    let (_, b) = f.report().await;
    assert_eq!(b.len(), 1, "row of b deleted even after a ping");
}

/// A pool that already holds several connections: how often is the wrong one used?
#[tokio::test(flavor = "multi_thread")]
async fn my_use_with_a_warm_pool() {
    let mut f = my("use_warm").await;
    let warm = tokio::join!(
        f.editor("w1", "SELECT SLEEP(1)"),
        f.editor("w2", "SELECT SLEEP(1)"),
        f.editor("w3", "SELECT SLEEP(1)"),
        f.editor("w4", "SELECT SLEEP(1)"),
        f.editor("w5", "SELECT SLEEP(1)")
    );
    assert!(warm.0.is_ok() && warm.4.is_ok());
    f.editor("console", &format!("USE {}", f.b)).await.unwrap();
    for n in 100..120 {
        records::insert_record(
            &f.rt, None, &f.id, "t".into(),
            map(&[("id", json!(n)), ("name", json!("warm"))]), None, None,
        )
        .await
        .expect("insert");
    }
    let (a, b) = f.report().await;
    println!("  20 grid inserts: {} landed in a, {} in b", a.len() - 1, b.len() - 1);
    assert_eq!(b.len(), 1, "grid inserts landed in b");
}

#[tokio::test(flavor = "multi_thread")]
async fn my_control_grid_delete_of_a_referenced_row_is_refused() {
    let mut f = my("ctl_fk").await;
    f.editor("console", "SELECT 1").await.unwrap();
    assert!(f.grid_delete("t", 1).await.is_err());
    f.report().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn my_session_variable_from_editor_reaches_the_grid() {
    let mut f = my("fk_off").await;
    f.editor("console", "SET FOREIGN_KEY_CHECKS = 0").await.unwrap();
    let out = f.grid_delete("t", 1).await;
    f.report().await;
    assert!(out.is_err(), "grid delete ran with the console tab's FOREIGN_KEY_CHECKS=0: {out:?}");
}

// ---------------------------------------------------------------- SQLite

struct Lite {
    params: ConnectionParams,
    rt: RuntimeContext,
    id: String,
    path: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

async fn raw(path: &Path) -> SqliteConnection {
    SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .busy_timeout(Duration::from_secs(1)),
    )
    .await
    .unwrap()
}

async fn lite(tag: &str) -> Lite {
    tabularis_lib::drivers::registry::register_driver(sqlite::SqliteDriver::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.db");
    let mut c = raw(&path).await;
    c.execute("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT); INSERT INTO t VALUES (1, 'first')")
        .await
        .unwrap();
    c.close().await.unwrap();
    let id = format!("lite-{tag}");
    let params = ConnectionParams {
        driver: "sqlite".into(),
        database: DatabaseSelection::Single(path.to_string_lossy().into_owned()),
        connection_id: Some(id.clone()),
        ..Default::default()
    };
    let rt = runtime(dir.path(), &id, &params);
    Lite { params, rt, id, path, _dir: dir }
}

impl Lite {
    async fn editor(&self, sql: &str) -> Result<(), String> {
        let tab = format!("{}-console", self.id);
        let out = sqlite::SqliteDriver::new()
            .execute_query_in_session(
                &self.params, sql, None, 1, None, Some(QuerySession::auto_commit(&tab)),
            )
            .await;
        match out {
            Ok((r, in_tx)) => {
                println!("  editor `{sql}` -> rows={:?} in_transaction={in_tx}", r.rows);
                Ok(())
            }
            Err(e) => {
                println!("  editor `{sql}` -> ERROR {e}");
                Err(e)
            }
        }
    }

    async fn grid_insert(&self, id: i64) -> Result<u64, String> {
        let out = records::insert_record(
            &self.rt, None, &self.id, "t".into(),
            map(&[("id", json!(id)), ("name", json!("from grid"))]), None, None,
        )
        .await;
        println!("  grid insert_record(id={id}) -> {out:?}");
        out
    }

    async fn committed(&self) -> i64 {
        let mut c = raw(&self.path).await;
        let n: i64 = c.fetch_one("SELECT COUNT(*) FROM t").await.unwrap().get(0);
        c.close().await.unwrap();
        n
    }

    async fn disconnect(&self) {
        close_pools_for_connection_id("sqlite", &self.id).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn lite_control_grid_insert_is_saved() {
    let f = lite("ctl").await;
    f.editor("SELECT 1").await.unwrap();
    assert_eq!(f.grid_insert(2).await, Ok(1));
    assert_eq!(f.committed().await, 2);
    f.disconnect().await;
    assert_eq!(f.committed().await, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn lite_begin_in_editor_then_grid_insert_then_disconnect() {
    let f = lite("begin").await;
    f.editor("BEGIN").await.unwrap();
    assert_eq!(f.grid_insert(2).await, Ok(1), "the grid reports success");
    println!("  rows other programs see while connected: {}", f.committed().await);
    let mut other = raw(&f.path).await;
    let write = other.execute("INSERT INTO t VALUES (99, 'other program')").await;
    println!("  another program writing: {:?}", write.map(|r| r.rows_affected()).map_err(|e| e.to_string()));
    other.close().await.unwrap();
    f.disconnect().await;
    let mut c = raw(&f.path).await;
    let kept: i64 = c.fetch_one("SELECT COUNT(*) FROM t WHERE id = 2").await.unwrap().get(0);
    println!("  after disconnect, grid row present: {kept}");
    assert_eq!(kept, 1, "the row the grid reported saved is gone");
}

// ---------------------------------------------------------------- run 2

/// Record which connection and database each grid insert used.
async fn add_trigger(f: &mut My) {
    for db in [f.a.clone(), f.b.clone()] {
        let sql = format!(
            "CREATE TRIGGER {db}.who BEFORE INSERT ON {db}.t FOR EACH ROW \
             SET NEW.name = CONCAT('conn ', CONNECTION_ID())"
        );
        f.admin.execute(sqlx::raw_sql(&sql)).await.expect("trigger");
    }
}

async fn processlist(f: &mut My, when: &str) {
    let sql = format!(
        "SELECT CONCAT(ID, ' on ', COALESCE(DB, '-')) FROM information_schema.PROCESSLIST \
         WHERE DB IN ('{}', '{}') ORDER BY ID",
        f.a, f.b
    );
    let rows = f.admin.fetch_all(sqlx::raw_sql(&sql)).await.expect("processlist");
    let all: Vec<String> = rows.iter().map(|r| r.try_get_unchecked::<String, _>(0).unwrap()).collect();
    println!("  app connections {when}: {all:?}");
}

async fn twenty_inserts(f: &mut My) -> (usize, usize) {
    for n in 100..120 {
        records::insert_record(
            &f.rt, None, &f.id, "t".into(),
            map(&[("id", json!(n)), ("name", json!("x"))]), None, None,
        )
        .await
        .expect("insert");
    }
    let (a, b) = f.report().await;
    let (a, b) = (a.len() - 1, b.len() - 1);
    println!("  20 grid inserts: {a} in a, {b} in b");
    (a, b)
}

#[tokio::test(flavor = "multi_thread")]
async fn r2_my_control_twenty_inserts_without_use() {
    let mut f = my("r2_ctl").await;
    add_trigger(&mut f).await;
    f.editor("console", "SELECT 1").await.unwrap();
    f.where_am_i("console").await;
    assert_eq!(twenty_inserts(&mut f).await, (20, 0));
    processlist(&mut f, "after").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn r2_my_use_once_then_twenty_inserts() {
    let mut f = my("r2_use").await;
    add_trigger(&mut f).await;
    f.editor("console", "SELECT 1").await.unwrap();
    f.editor("console", &format!("USE {}", f.b)).await.unwrap();
    processlist(&mut f, "after USE").await;
    assert_eq!(twenty_inserts(&mut f).await, (20, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn r2_my_use_then_ping_then_twenty_inserts() {
    let mut f = my("r2_ping").await;
    add_trigger(&mut f).await;
    f.editor("console", "SELECT 1").await.unwrap();
    f.editor("console", &format!("USE {}", f.b)).await.unwrap();
    mysql::MysqlDriver::new().ping(&f.params).await.expect("ping");
    processlist(&mut f, "after one health ping").await;
    assert_eq!(twenty_inserts(&mut f).await, (20, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn r2_my_run_all_with_use_then_twenty_inserts() {
    let mut f = my("r2_batch").await;
    add_trigger(&mut f).await;
    let queries = vec![format!("USE {}", f.b), "SELECT COUNT(*) FROM t".to_string()];
    let tab = format!("{}-console", f.id);
    tab_session::execute_batch_in_session(
        &f.params, &queries, None, 1, None, Some(QuerySession::auto_commit(&tab)), None,
    )
    .await
    .unwrap();
    assert_eq!(twenty_inserts(&mut f).await, (20, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn r2_my_foreign_key_checks_off_then_six_deletes() {
    let mut f = my("r2_fk").await;
    f.editor("console", "SELECT 1").await.unwrap();
    for n in 2..=6 {
        let sql = format!(
            "INSERT INTO {0}.t VALUES ({n}, 'p'); INSERT INTO {0}.child VALUES ({n}0, {n})",
            f.a
        );
        f.admin.execute(sqlx::raw_sql(&sql)).await.unwrap();
    }
    f.editor("console", "SET FOREIGN_KEY_CHECKS = 0").await.unwrap();
    let mut accepted = 0;
    for id in 1..=6 {
        if f.grid_delete("t", id).await.is_ok() {
            accepted += 1;
        }
    }
    println!("  grid deletes of referenced rows accepted: {accepted} of 6");
    assert_eq!(accepted, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn r2_lite_begin_then_six_grid_inserts() {
    let f = lite("six").await;
    f.editor("BEGIN").await.unwrap();
    let mut ok = 0;
    for id in 2..8 {
        if f.grid_insert(id).await.is_ok() {
            ok += 1;
        }
    }
    let visible = f.committed().await - 1;
    f.disconnect().await;
    let kept = f.committed().await - 1;
    println!("  grid said OK: {ok}; visible to others before disconnect: {visible}; kept after: {kept}");
    assert_eq!(kept, ok);
}

#[tokio::test(flavor = "multi_thread")]
async fn r2_lite_begin_insert_commit_in_separate_runs() {
    let f = lite("commit").await;
    let begin = f.editor("BEGIN").await;
    let insert = f.editor("INSERT INTO t VALUES (2, 'typed')").await;
    let commit = f.editor("COMMIT").await;
    println!("  visible to others after COMMIT: {}", f.committed().await - 1);
    f.disconnect().await;
    println!("  kept after disconnect: {}", f.committed().await - 1);
    assert!(begin.is_ok() && insert.is_ok() && commit.is_ok());
}

// ---------------------------------------------------------------- run 3

/// The grid's update carries the old value. `same`: does b's row hold it too?
async fn ui_style_updates(tag: &str, same: bool) {
    let mut f = my(tag).await;
    for db in [f.a.clone(), f.b.clone()] {
        for n in 2..=20 {
            let name = if same { "old".to_string() } else { format!("old in {db}") };
            let sql = format!("INSERT INTO {db}.t VALUES ({n}, '{name}')");
            f.admin.execute(sqlx::raw_sql(&sql)).await.unwrap();
        }
    }
    let a = f.a.clone();
    f.editor("console", "SELECT 1").await.unwrap();
    f.editor("console", &format!("USE {}", f.b)).await.unwrap();
    let old_in_a = if same { "old".to_string() } else { format!("old in {a}") };
    let (mut ok1, mut zero, mut err) = (0, 0, 0);
    for n in 2..=20 {
        let out = records::update_record(
            &f.rt, None, &f.id, "t".into(), map(&[("id", json!(n))]), "name".into(),
            json!("edited"), Some(map(&[("name", json!(old_in_a.clone()))])), None, None,
        )
        .await;
        match out {
            Ok(1) => ok1 += 1,
            Ok(_) => zero += 1,
            Err(e) => {
                println!("  update {n} -> {e}");
                err += 1
            }
        }
    }
    let (a, b) = f.report().await;
    let edited = |rows: &[String]| rows.iter().filter(|r| r.ends_with(":edited")).count();
    println!(
        "  19 updates with old value: Ok(1)={ok1} Ok(0)={zero} Err={err}; edited in a={} in b={}",
        edited(&a),
        edited(&b)
    );
    assert_eq!((edited(&a), edited(&b)), (19, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn r3_my_update_with_old_value_rows_identical() {
    ui_style_updates("r3_same", true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn r3_my_update_with_old_value_rows_differ() {
    ui_style_updates("r3_diff", false).await;
}

async fn twenty_deletes(tag: &str, use_b: bool) {
    let mut f = my(tag).await;
    for db in [f.a.clone(), f.b.clone()] {
        let mut sql = format!("DELETE FROM {db}.child; ");
        for n in 2..=20 {
            sql.push_str(&format!("INSERT INTO {db}.t VALUES ({n}, 'p'); "));
        }
        f.admin.execute(sqlx::raw_sql(&sql)).await.unwrap();
    }
    f.editor("console", "SELECT 1").await.unwrap();
    if use_b {
        f.editor("console", &format!("USE {}", f.b)).await.unwrap();
    }
    processlist(&mut f, "before deletes").await;
    for n in 1..=20 {
        f.grid_delete("t", n).await.ok();
    }
    let (a, b) = f.report().await;
    let (from_a, from_b) = (20 - a.len(), 20 - b.len());
    println!("  20 grid deletes: {from_a} removed from a, {from_b} removed from b");
    assert_eq!((from_a, from_b), (20, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn r3_my_control_twenty_deletes_without_use() {
    twenty_deletes("r3_delctl", false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn r3_my_twenty_deletes_after_use() {
    twenty_deletes("r3_del", true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn r3_my_warm_pool_logged() {
    let mut f = my("r3_warm").await;
    add_trigger(&mut f).await;
    let _ = tokio::join!(
        f.editor("w1", "SELECT SLEEP(1)"),
        f.editor("w2", "SELECT SLEEP(1)"),
        f.editor("w3", "SELECT SLEEP(1)"),
        f.editor("w4", "SELECT SLEEP(1)"),
        f.editor("w5", "SELECT SLEEP(1)")
    );
    processlist(&mut f, "after warming").await;
    f.editor("console", &format!("USE {}", f.b)).await.unwrap();
    processlist(&mut f, "after USE").await;
    assert_eq!(twenty_inserts(&mut f).await, (20, 0));
}
