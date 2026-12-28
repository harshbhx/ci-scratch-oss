#![allow(dead_code, unused_imports)]
use futures::FutureExt;
use sqlx::mysql::{MySqlConnectOptions, MySqlSslMode};
use sqlx::{Connection, Executor, MySqlConnection, Row};
use std::net::IpAddr;
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tabularis_lib::application::database_transfers::{
    dump_database, import_database, DumpCancellationState, DumpDestination, ImportSource,
};
use tabularis_lib::drivers::mysql;
use tabularis_lib::dump_commands::DumpOptions;
use tabularis_lib::models::{
    ConnectionParams, ConnectionsFile, DatabaseSelection, SavedConnection,
};
use tabularis_lib::pool_manager::close_pool;
use tabularis_lib::runtime::events::NoopRuntimeEvents;
use tabularis_lib::runtime::paths::FixedRuntimePaths;
use tabularis_lib::runtime::RuntimeContext;

fn required_env(suffix: &str) -> String {
    let key = format!("TABULARIS_TEST_MYSQL{suffix}");
    std::env::var(&key).unwrap_or_else(|_| panic!("set {key} explicitly for the disposable server"))
}

fn quoted(identifier: &str) -> String {
    format!("`{}`", identifier.replace('`', "``"))
}

async fn execute(connection: &mut MySqlConnection, sql: &str) {
    connection
        .execute(sqlx::raw_sql(sql))
        .await
        .unwrap_or_else(|error| panic!("fixture SQL failed: {error}; SQL: {sql}"));
}

struct NoSecrets;

impl tabularis_lib::runtime::secrets::RuntimeSecrets for NoSecrets {
    fn get(&self, _account: &str) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn set(&self, _account: &str, _value: &str) -> Result<(), String> {
        Ok(())
    }

    fn delete(&self, _account: &str) -> Result<(), String> {
        Ok(())
    }
}

/// A runtime whose only saved connection, `mysql`, is the test server.
fn runtime(dir: &Path, params: &ConnectionParams) -> RuntimeContext {
    let runtime = RuntimeContext::new(
        Arc::new(FixedRuntimePaths::new(dir.to_path_buf(), dir.to_path_buf())),
        Arc::new(NoopRuntimeEvents),
        Arc::new(NoSecrets),
    );
    let connection = SavedConnection {
        managed_by: None,
        id: "mysql".to_string(),
        name: "mysql".to_string(),
        params: params.clone(),
        plugin_secret_keys: Vec::new(),
        group_id: None,
        sort_order: None,
        detect_json_in_text_columns: None,
        appearance: None,
        tag_ids: None,
        environment: None,
        managed: false,
    };
    tabularis_lib::persistence::save_connections_file(
        &runtime.paths.connections_file(),
        &ConnectionsFile {
            connections: vec![connection],
            ..Default::default()
        },
    )
    .expect("save the test connection");
    runtime
}

/// Every column as text, binary ones as hex, so the two tables compare exactly.
async fn rows(connection: &mut MySqlConnection, database: &str) -> Vec<Vec<Option<String>>> {
    let sql = format!(
        "SELECT CAST(id AS CHAR), note, CAST(price AS CHAR), CAST(paid AS CHAR), \
         CAST(at AS CHAR), CAST(meta AS CHAR), HEX(raw), CAST(raw IS NULL AS CHAR), kind, \
         CAST(f AS CHAR), v FROM {}.orders ORDER BY id",
        quoted(database)
    );
    text_rows(connection, &sql).await
}

/// The result of `sql`, every value as text.
async fn text_rows(connection: &mut MySqlConnection, sql: &str) -> Vec<Vec<Option<String>>> {
    connection
        .fetch_all(sqlx::raw_sql(sql))
        .await
        .expect("read the table back")
        .iter()
        .map(|row| {
            (0..row.len())
                .map(|index| row.try_get::<Option<String>, _>(index).unwrap())
                .collect()
        })
        .collect()
}

/// Dumps `tables` of the source database into `path`.
async fn dump(runtime: &RuntimeContext, path: &Path, tables: &[&str]) {
    dump_database(
        runtime,
        &DumpCancellationState::default(),
        None,
        "mysql".to_string(),
        DumpDestination::ServerPath(path.to_path_buf()),
        DumpOptions {
            format: None,
            structure: true,
            data: true,
            tables: Some(tables.iter().map(|table| table.to_string()).collect()),
        },
        None,
        None,
    )
    .await
    .expect("dump");
}

/// "Run SQL File" with `path` on the `target` database.
async fn restore(runtime: &RuntimeContext, path: &Path, target: &str) -> Result<(), String> {
    import_database(
        runtime,
        &DumpCancellationState::default(),
        None,
        "mysql".to_string(),
        ImportSource::ServerPath(path.to_path_buf()),
        None,
        Some(target.to_string()),
        false,
    )
    .await
}


fn env_params(database: &str, ssl: &str) -> ConnectionParams {
    ConnectionParams {
        driver: "mysql".into(),
        host: Some(required_env("_HOST")),
        port: Some(required_env("_PORT").parse().unwrap()),
        username: Some(required_env("_USER")),
        password: Some(required_env("_PASSWORD")),
        database: DatabaseSelection::Single(database.into()),
        ssl_mode: Some(ssl.into()),
        ..Default::default()
    }
}

async fn open(ssl: MySqlSslMode) -> MySqlConnection {
    let p = env_params("x", "required");
    MySqlConnection::connect_with(
        &MySqlConnectOptions::new()
            .host(p.host.as_deref().unwrap())
            .port(p.port.unwrap())
            .username(p.username.as_deref().unwrap())
            .password(p.password.as_deref().unwrap())
            .pipes_as_concat(false)
            .no_engine_substitution(false)
            .ssl_mode(ssl),
    )
    .await
    .expect("connect")
}

async fn show(c: &mut MySqlConnection, sql: &str) -> String {
    match c.fetch_all(sqlx::raw_sql(sql)).await {
        Ok(rows) => format!(
            "{:?}",
            rows.iter()
                .map(|r| (0..r.len())
                    .map(|i| r
                        .try_get_unchecked::<Option<String>, _>(i)
                        .unwrap_or_else(|e| Some(e.to_string())))
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>()
        ),
        Err(e) => format!("ERR {e}"),
    }
}

async fn close(params: &ConnectionParams) {
    close_pool(&ConnectionParams {
        connection_id: Some("mysql".into()),
        ..params.clone()
    })
    .await;
}

#[tokio::test]
#[ignore = "probe"]
async fn probe_global_modes() {
    tabularis_lib::drivers::registry::register_driver(mysql::MysqlDriver::new()).await;
    let mut admin = open(MySqlSslMode::Required).await;
    let original = text_rows(&mut admin, "SELECT @@GLOBAL.sql_mode").await[0][0]
        .clone()
        .unwrap();
    println!("PROBE original global: {original}");
    let script_ansi = Some("SET SESSION sql_mode='ANSI_QUOTES'".to_string());
    let cases: Vec<(&str, Option<bool>, Option<String>)> = vec![
        ("", None, None),
        ("NO_BACKSLASH_ESCAPES", None, None),
        ("ANSI_QUOTES", None, None),
        ("ANSI_QUOTES,NO_BACKSLASH_ESCAPES", None, None),
        ("PIPES_AS_CONCAT", None, None),
        ("IGNORE_SPACE", None, None),
        ("ANSI", None, None),
        ("", Some(false), None),
        ("", None, script_ansi.clone()),
        ("NO_BACKSLASH_ESCAPES", None, script_ansi),
    ];
    for (n, (mode, pipes, script)) in cases.into_iter().enumerate() {
        let label = format!("[global+{mode:?} pipes={pipes:?} script={}]", script.is_some());
        let mut all = original.clone();
        if !mode.is_empty() {
            all = format!("{all},{mode}");
        }
        execute(&mut admin, &format!("SET GLOBAL sql_mode='{all}'")).await;
        let mut c = open(MySqlSslMode::Required).await;
        execute(&mut c, "SET SESSION sql_mode=''").await;
        let (a, b, r) = (format!("probe_a{n}"), format!("probe_b{n}"), format!("probe_r{n}"));
        for d in [&a, &b, &r] {
            execute(&mut c, &format!("DROP DATABASE IF EXISTS {d}")).await;
            execute(&mut c, &format!("CREATE DATABASE {d}")).await;
        }
        execute(&mut c, &format!("CREATE TABLE {a}.t (id int PRIMARY KEY, note varchar(100) DEFAULT 'it''s', g varchar(120) GENERATED ALWAYS AS (concat(note,'|x')) STORED, n int CHECK (n = 1 OR n = 2), `count` int)")).await;
        execute(&mut c, &format!("INSERT INTO {a}.t (id,note,n,`count`) VALUES (1, CONCAT('a',CHAR(39),'b',CHAR(34),'c',CHAR(92),'d',CHAR(10),'e||f'), 1, 2)")).await;
        let mut params = env_params(&a, "required");
        params.pipes_as_concat = pipes;
        params.startup_script = script.clone();
        let temp = tempfile::tempdir().unwrap();
        let dump_rt = runtime(temp.path(), &params);
        let path = temp.path().join("d.sql");
        let dumped = AssertUnwindSafe(dump(&dump_rt, &path, &["t"])).catch_unwind().await;
        close(&params).await;
        let sql = format!("SELECT HEX(note), HEX(g), CAST(n AS CHAR), CAST(`count` AS CHAR) FROM {a}.t");
        let source = show(&mut c, &sql).await;
        params.database = DatabaseSelection::Single(b.clone());
        let temp2 = tempfile::tempdir().unwrap();
        let rt = runtime(temp2.path(), &params);
        if dumped.is_ok() {
            let outcome = restore(&rt, &path, &b).await.map_err(|e| e.chars().take(160).collect::<String>());
            let got = show(&mut c, &sql.replace(&format!("{a}.t"), &format!("{b}.t"))).await;
            println!("PROBE {label} dump-restore: {outcome:?} same={}", got == source);
        } else {
            println!("PROBE {label} dump failed");
        }
        close(&params).await;
        params.database = DatabaseSelection::Single(r.clone());
        let temp3 = tempfile::tempdir().unwrap();
        let rt = runtime(temp3.path(), &params);
        let file = temp3.path().join("p.sql");
        std::fs::write(&file, "DELIMITER //\nCREATE PROCEDURE p(IN n INT)\nBEGIN\nIF n = 1 || n = 2 THEN SELECT 'yes' AS r; ELSE SELECT 'no' AS r; END IF;\nEND//\nDELIMITER ;\n").unwrap();
        let outcome = restore(&rt, &file, &r).await;
        let call = show(&mut c, &format!("CALL {r}.p(1)")).await;
        let saved = show(&mut c, &format!("SELECT CAST(SQL_MODE AS CHAR) FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA='{r}'")).await;
        println!("PROBE {label} routine: {outcome:?} call={call} mode={saved}");
        close(&params).await;
    }
    execute(&mut admin, &format!("SET GLOBAL sql_mode='{original}'")).await;
}

#[tokio::test]
#[ignore = "probe"]
async fn probe_vitess() {
    tabularis_lib::drivers::registry::register_driver(mysql::MysqlDriver::new()).await;
    let mut c = open(MySqlSslMode::Disabled).await;
    println!("PROBE vitess version {}", show(&mut c, "SELECT VERSION()").await);
    execute(&mut c, "USE test").await;
    for sql in [
        "SELECT @@SESSION.sql_mode, @@GLOBAL.sql_mode",
        "SET SESSION sql_mode = 'STRICT_TRANS_TABLES,NO_ENGINE_SUBSTITUTION'",
        "SELECT @@SESSION.sql_mode",
        "SET SESSION sql_mode = ''",
        "SELECT 1 || 0",
    ] {
        println!("PROBE vitess {sql} => {}", show(&mut c, sql).await);
    }
    for pipes in [None, Some(false)] {
        let table = format!("probe_{}", pipes.is_some());
        execute(&mut c, &format!("DROP TABLE IF EXISTS {table}")).await;
        let mut params = env_params("test", "disabled");
        params.pipes_as_concat = pipes;
        let temp = tempfile::tempdir().unwrap();
        let rt = runtime(temp.path(), &params);
        let file = temp.path().join("v.sql");
        std::fs::write(&file, format!("CREATE TABLE {table} (id int PRIMARY KEY, m text, p int);\nINSERT INTO {table} VALUES (1, @@SESSION.sql_mode, 1 || 0);\nINSERT INTO {table} VALUES (2, 'x', 2);\n")).unwrap();
        let outcome = restore(&rt, &file, "test").await;
        let rows = show(&mut c, &format!("SELECT CAST(id AS CHAR), m, CAST(p AS CHAR) FROM {table} ORDER BY id")).await;
        println!("PROBE vitess import pipes={pipes:?}: {outcome:?} {rows}");
        close(&params).await;
    }
}
