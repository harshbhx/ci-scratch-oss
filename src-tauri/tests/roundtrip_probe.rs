//! Research probe: does a value survive dump -> import? Each test compares the
//! original with what came back, read over a separate raw connection.

use sqlx::mysql::{MySqlConnectOptions, MySqlSslMode};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Connection, Executor, MySqlConnection, Row, SqliteConnection};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tabularis_lib::application::database_transfers::{
    dump_database, import_database, DumpCancellationState, DumpDestination, ImportSource,
};
use tabularis_lib::application::table_transfers::{
    export_table, import_table, IfTableExists, TableExportDestination, TableExportOptions,
    TableImportOptions, TableImportSource,
};
use tabularis_lib::drivers::{mysql, sqlite};
use tabularis_lib::dump_commands::DumpOptions;
use tabularis_lib::export::{run_export, ExportCancellationState, ExportFormat};
use tabularis_lib::models::{ConnectionParams, ConnectionsFile, DatabaseSelection, SavedConnection};
use tabularis_lib::pool_manager::{close_pool_with_id, get_mysql_pool};
use tabularis_lib::runtime::events::NoopRuntimeEvents;
use tabularis_lib::runtime::paths::FixedRuntimePaths;
use tabularis_lib::runtime::RuntimeContext;
use tabularis_lib::table_sql::TableSqlContent;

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

fn runtime(dir: &Path, conns: &[(&str, ConnectionParams)]) -> RuntimeContext {
    let runtime = RuntimeContext::new(
        Arc::new(FixedRuntimePaths::new(dir.to_path_buf(), dir.to_path_buf())),
        Arc::new(NoopRuntimeEvents),
        Arc::new(NoSecrets),
    );
    let connections = conns
        .iter()
        .map(|(id, params)| SavedConnection {
            managed_by: None,
            id: id.to_string(),
            name: id.to_string(),
            params: params.clone(),
            plugin_secret_keys: Vec::new(),
            group_id: None,
            sort_order: None,
            detect_json_in_text_columns: None,
            appearance: None,
            tag_ids: None,
            environment: None,
            managed: false,
        })
        .collect();
    tabularis_lib::persistence::save_connections_file(
        &runtime.paths.connections_file(),
        &ConnectionsFile {
            connections,
            ..Default::default()
        },
    )
    .expect("save connections");
    runtime
}

async fn dump(rt: &RuntimeContext, conn: &str, path: &Path, tables: Option<Vec<String>>) -> String {
    dump_database(
        rt,
        &DumpCancellationState::default(),
        None,
        conn.to_string(),
        DumpDestination::ServerPath(path.to_path_buf()),
        DumpOptions {
            format: None,
            structure: true,
            data: true,
            tables,
        },
        None,
        None,
    )
    .await
    .expect("dump");
    std::fs::read_to_string(path).expect("read dump")
}

async fn import(rt: &RuntimeContext, conn: &str, path: &Path) -> Result<(), String> {
    import_database(
        rt,
        &DumpCancellationState::default(),
        None,
        conn.to_string(),
        ImportSource::ServerPath(path.to_path_buf()),
        None,
        None,
        false,
    )
    .await
}

/// "Export table to SQL" then "Import table from SQL": the control path.
async fn table_copy(rt: &RuntimeContext, from: &str, to: &str, table: &str, dir: &Path) -> Result<(), String> {
    let path = dir.join(format!("{table}.table.sql"));
    export_table(
        rt,
        &ExportCancellationState::default(),
        None,
        from.to_string(),
        TableExportOptions {
            table: table.to_string(),
            content: TableSqlContent::StructureAndData,
            schema: None,
            database: None,
        },
        TableExportDestination::ServerPath(path.clone()),
    )
    .await?;
    import_table(
        rt,
        &DumpCancellationState::default(),
        None,
        to.to_string(),
        TableImportSource::ServerPath(path),
        TableImportOptions {
            if_exists: IfTableExists::Fail,
            schema: None,
            database: None,
        },
    )
    .await
    .map(|_| ())
}

fn short(s: &str) -> String {
    s.chars().take(1500).collect()
}

// ---------------------------------------------------------------- MySQL

struct My {
    admin: MySqlConnection,
    rt: RuntimeContext,
    src: String,
    dst: String,
    ctl: String,
    params: ConnectionParams,
    dir: tempfile::TempDir,
}

fn my_params(db: &str) -> ConnectionParams {
    ConnectionParams {
        driver: "mysql".into(),
        host: Some("127.0.0.1".into()),
        port: Some(3306),
        username: Some("root".into()),
        password: Some("root".into()),
        database: DatabaseSelection::Single(db.into()),
        ssl_mode: Some("required".into()),
        ..Default::default()
    }
}

async fn my(tag: &str) -> My {
    tabularis_lib::drivers::registry::register_driver(mysql::MysqlDriver::new()).await;
    let opts = MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(3306)
        .username("root")
        .password("root")
        .ssl_mode(MySqlSslMode::Required);
    let mut admin = MySqlConnection::connect_with(&opts).await.expect("connect mysql");
    let (src, dst, ctl) = (format!("{tag}_src"), format!("{tag}_dst"), format!("{tag}_ctl"));
    for db in [&src, &dst, &ctl] {
        admin
            .execute(sqlx::raw_sql(&format!("CREATE DATABASE {db}")))
            .await
            .expect("create db");
    }
    let dir = tempfile::tempdir().unwrap();
    let rt = runtime(
        dir.path(),
        &[("src", my_params(&src)), ("dst", my_params(&dst)), ("ctl", my_params(&ctl))],
    );
    My {
        admin,
        rt,
        params: my_params(&src),
        src,
        dst,
        ctl,
        dir,
    }
}

impl My {
    async fn run(&mut self, sql: &str) {
        self.admin
            .execute(sqlx::raw_sql(&format!("USE {}; {sql}", self.src)))
            .await
            .unwrap_or_else(|e| panic!("fixture: {e}: {sql}"));
    }
    async fn read(&mut self, db: &str, sql: &str) -> Vec<String> {
        let sql = sql.replace("{db}", db);
        self.admin
            .fetch_all(sqlx::raw_sql(&sql))
            .await
            .unwrap_or_else(|e| panic!("read: {e}: {sql}"))
            .iter()
            .map(|r| {
                r.try_get_unchecked::<Option<String>, _>(0)
                    .unwrap()
                    .unwrap_or_else(|| "<SQL NULL>".into())
            })
            .collect()
    }
    /// Table export/import must keep the values (control), then dump/import is checked.
    async fn check(&mut self, table: &str, sql: &str) {
        let (src, dst, ctl) = (self.src.clone(), self.dst.clone(), self.ctl.clone());
        let original = self.read(&src, sql).await;
        let control = table_copy(&self.rt, "src", "ctl", table, self.dir.path()).await;
        match control {
            Ok(()) => {
                let back = self.read(&ctl, sql).await;
                println!("CONTROL table export/import: same={} {:?}", back == original, back);
            }
            Err(e) => println!("CONTROL table export/import FAILED: {}", short(&e)),
        }
        let path = self.dir.path().join("dump.sql");
        let file = dump(&self.rt, "src", &path, None).await;
        println!("DUMP FILE:\n{}", short(&file));
        if let Err(e) = import(&self.rt, "dst", &path).await {
            panic!("import of Tabularis' own dump FAILED.\noriginal: {original:?}\nerror: {}", short(&e));
        }
        let back = self.read(&dst, sql).await;
        assert_eq!(back, original, "left = came back from dump+import, right = original");
    }
}

#[tokio::test]
async fn my_control_plain_values() {
    let mut m = my("ctrl").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, v TEXT, b BIGINT, d DECIMAL(10,4), x DATETIME(6), j JSON); \
           INSERT INTO t VALUES (1,'it''s a \\\\ path; -- ok 😀', 9223372036854775807, 12.3400, '2026-03-01 10:00:00.123456', '{\"a\":\"b\\\\nc\"}'), (2,'',NULL,NULL,NULL,NULL), (3,NULL,NULL,NULL,NULL,NULL)").await;
    m.check("t", "SELECT CONCAT_WS('|', id, IFNULL(HEX(v),'N'), IFNULL(b,'N'), IFNULL(d,'N'), IFNULL(x,'N'), IFNULL(j,'N')) FROM {db}.t ORDER BY id").await;
}

#[tokio::test]
async fn my_text_blank_line() {
    let mut m = my("blank").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, v TEXT); INSERT INTO t VALUES (1, 'para one\\n\\npara two')").await;
    m.check("t", "SELECT REPLACE(v, CHAR(10), '<LF>') FROM {db}.t ORDER BY id").await;
}

#[tokio::test]
async fn my_text_dash_line() {
    let mut m = my("dash").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, v TEXT); INSERT INTO t VALUES (1, 'Regards\\n-- \\nHarsh\\nbye')").await;
    m.check("t", "SELECT REPLACE(v, CHAR(10), '<LF>') FROM {db}.t ORDER BY id").await;
}

#[tokio::test]
async fn my_text_semicolon_line() {
    let mut m = my("semi").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, v TEXT); INSERT INTO t VALUES (1, 'a = 1;\\nb = 2')").await;
    m.check("t", "SELECT REPLACE(v, CHAR(10), '<LF>') FROM {db}.t ORDER BY id").await;
}

#[tokio::test]
async fn my_blob_small() {
    let mut m = my("blobs").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, v BLOB); INSERT INTO t VALUES (1, X'00FF10FE')").await;
    m.check("t", "SELECT CONCAT(LENGTH(v), ' bytes, starts ', LEFT(HEX(v), 60)) FROM {db}.t ORDER BY id").await;
}

#[tokio::test]
async fn my_blob_large() {
    let mut m = my("blobl").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, v MEDIUMBLOB); INSERT INTO t VALUES (1, REPEAT(X'AB', 20000))").await;
    m.check("t", "SELECT CONCAT(LENGTH(v), ' bytes, starts ', LEFT(HEX(v), 60)) FROM {db}.t ORDER BY id").await;
}

#[tokio::test]
async fn my_decimal_38_20() {
    let mut m = my("dec").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, v DECIMAL(38,20)); INSERT INTO t VALUES (1, 123456789012345678.12345678901234567890), (2, 1.5)").await;
    m.check("t", "SELECT CAST(v AS CHAR) FROM {db}.t ORDER BY id").await;
}

#[tokio::test]
async fn my_decimal_40_0() {
    let mut m = my("decw").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, v DECIMAL(40,0)); INSERT INTO t VALUES (1, 1234567890123456789012345678901234567890), (2, 7)").await;
    m.check("t", "SELECT CAST(v AS CHAR) FROM {db}.t ORDER BY id").await;
}

#[tokio::test]
async fn my_zero_date() {
    let mut m = my("zero").await;
    m.run("SET SESSION sql_mode=''; CREATE TABLE t (id INT PRIMARY KEY, d DATE, x DATETIME); INSERT INTO t VALUES (1, '0000-00-00', '0000-00-00 00:00:00'), (2,'2026-01-02','2026-01-02 03:04:05')").await;
    m.check("t", "SELECT CONCAT_WS('|', IFNULL(CAST(d AS CHAR),'NULL'), IFNULL(CAST(x AS CHAR),'NULL')) FROM {db}.t ORDER BY id").await;
}

#[tokio::test]
async fn my_geometry() {
    let mut m = my("geo").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, p POINT); INSERT INTO t VALUES (1, ST_GeomFromText('POINT(1 2)'))").await;
    m.check("t", "SELECT HEX(p) FROM {db}.t ORDER BY id").await;
}

#[tokio::test]
async fn my_generated_column() {
    let mut m = my("gen").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, price INT, total INT GENERATED ALWAYS AS (price*2) STORED); INSERT INTO t (id, price) VALUES (1, 21)").await;
    m.check("t", "SELECT CONCAT_WS('|', id, price, total) FROM {db}.t ORDER BY id").await;
}

#[tokio::test]
async fn my_auto_increment_zero() {
    let mut m = my("zid").await;
    m.run("SET SESSION sql_mode='NO_AUTO_VALUE_ON_ZERO'; CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, v VARCHAR(20)); INSERT INTO t VALUES (0, 'unknown user')").await;
    m.check("t", "SELECT CONCAT(id, '|', v) FROM {db}.t ORDER BY id").await;
}

/// A failed import must not leave pooled connections that never commit.
#[tokio::test]
async fn my_failed_import_then_edit_is_committed() {
    let mut m = my("poison").await;
    let dst = m.dst.clone();
    m.admin
        .execute(sqlx::raw_sql(&format!("CREATE TABLE {dst}.edits (id INT PRIMARY KEY)")))
        .await
        .unwrap();
    let path = m.dir.path().join("broken.sql");
    std::fs::write(&path, "SELECT * FROM table_that_does_not_exist;\n").unwrap();
    let result = import(&m.rt, "dst", &path).await;
    println!("import result: {result:?}");
    assert!(result.is_err());
    // The app keys pools by saved connection id: use the pool the import used.
    let mut params = my_params(&dst);
    params.connection_id = Some("dst".into());
    let pool = get_mysql_pool(&params).await.unwrap();
    for id in 0..30 {
        let mut c = pool.acquire().await.unwrap();
        let flags: (i64, i64) = sqlx::query_as("SELECT CAST(@@autocommit AS SIGNED), CAST(@@foreign_key_checks AS SIGNED)")
            .fetch_one(&mut *c)
            .await
            .unwrap();
        if flags != (1, 1) {
            println!("pooled connection {id}: autocommit={} foreign_key_checks={}", flags.0, flags.1);
        }
        sqlx::query(&format!("INSERT INTO edits VALUES ({id})"))
            .execute(&mut *c)
            .await
            .unwrap();
    }
    let seen = m.read(&dst, "SELECT CAST(COUNT(*) AS CHAR) FROM {db}.edits").await;
    assert_eq!(seen, vec!["30".to_string()], "rows visible to another connection, right = rows written");
}

/// Result export (CSV) of a binary value longer than the preview.
#[tokio::test]
async fn my_csv_export_blob_is_complete() {
    let mut m = my("csvb").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, v MEDIUMBLOB); INSERT INTO t VALUES (1, REPEAT(X'AB', 20000))").await;
    let mut out = Vec::new();
    run_export("mysql", &m.params, "SELECT v FROM t", &mut out, ExportFormat::Csv, b',', None, |_| {})
        .await
        .expect("export");
    check_blob_csv(&out, 20000);
}

fn check_blob_csv(out: &[u8], original: usize) {
    use base64::Engine;
    let text = String::from_utf8_lossy(out);
    let cell = text.lines().nth(1).expect("one row").trim_matches('"');
    println!("CSV cell starts: {}", short(&cell.chars().take(80).collect::<String>()));
    let data = cell.rsplit(':').next().unwrap();
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).expect("base64");
    assert_eq!(bytes.len(), original, "left = bytes in the exported file, right = bytes in the database");
}

/// A restore that fails over an existing table: are the old rows still there?
#[tokio::test]
async fn my_failed_restore_keeps_the_old_rows() {
    let mut m = my("lost").await;
    let (src, dst) = (m.src.clone(), m.dst.clone());
    m.run("CREATE TABLE t (id INT PRIMARY KEY, v TEXT); INSERT INTO t VALUES (1, 'a = 1;\\nb = 2')").await;
    m.admin
        .execute(sqlx::raw_sql(&format!("CREATE TABLE {dst}.t (id INT PRIMARY KEY, v TEXT); INSERT INTO {dst}.t VALUES (7,'old 1'), (8,'old 2'), (9,'old 3')")))
        .await
        .unwrap();
    let path = m.dir.path().join("dump.sql");
    dump(&m.rt, "src", &path, None).await;
    let result = import(&m.rt, "dst", &path).await;
    println!("import of {src} dump result: {result:?}");
    let rows = m.read(&dst, "SELECT CAST(COUNT(*) AS CHAR) FROM {db}.t").await;
    assert_eq!(rows, vec!["3".to_string()], "left = rows left in the target after the failed restore, right = rows before");
}

/// The value the grid (execute_query) and CSV export show for a wide DECIMAL.
#[tokio::test]
async fn my_grid_and_csv_show_wide_decimal() {
    let mut m = my("wide").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, a DECIMAL(40,0), b DECIMAL(38,20), c DECIMAL(10,2)); INSERT INTO t VALUES (1, 1234567890123456789012345678901234567890, 123456789012345678.12345678901234567890, 12.30)").await;
    let driver = tabularis_lib::drivers::registry::get_driver("mysql").await.unwrap();
    let result = driver
        .execute_query(&m.params, "SELECT a, b, c FROM t", None, 1, None)
        .await
        .expect("query");
    println!("GRID row: {:?}", result.rows[0]);
    let mut out = Vec::new();
    run_export("mysql", &m.params, "SELECT a, b, c FROM t", &mut out, ExportFormat::Csv, b',', None, |_| {})
        .await
        .expect("export");
    let csv = String::from_utf8(out).unwrap();
    let original = m.read(&m.src.clone(), "SELECT CONCAT_WS(',', a, b, c) FROM {db}.t").await;
    assert_eq!(csv.lines().nth(1).unwrap(), original[0], "left = CSV export, right = database");
}

/// The same through the driver call the SQL editor uses, with a control first.
#[tokio::test]
async fn my_failed_import_then_editor_insert_is_committed() {
    let mut m = my("editor").await;
    let dst = m.dst.clone();
    m.admin
        .execute(sqlx::raw_sql(&format!("CREATE TABLE {dst}.edits (id INT PRIMARY KEY)")))
        .await
        .unwrap();
    let mut params = my_params(&dst);
    params.connection_id = Some("dst".into());
    let driver = tabularis_lib::drivers::registry::get_driver("mysql").await.unwrap();
    for id in 0..20 {
        driver
            .execute_query(&params, &format!("INSERT INTO edits VALUES ({id})"), None, 1, None)
            .await
            .expect("insert");
    }
    let count = "SELECT CAST(COUNT(*) AS CHAR) FROM {db}.edits";
    assert_eq!(m.read(&dst, count).await, vec!["20".to_string()], "control, before any import");

    let path = m.dir.path().join("broken.sql");
    std::fs::write(&path, "SELECT * FROM table_that_does_not_exist;\n").unwrap();
    assert!(import(&m.rt, "dst", &path).await.is_err());

    let mut reported_ok = 0;
    for id in 100..120 {
        let result = driver
            .execute_query(&params, &format!("INSERT INTO edits VALUES ({id})"), None, 1, None)
            .await;
        if result.is_ok() {
            reported_ok += 1;
        } else {
            println!("insert {id}: {result:?}");
        }
    }
    println!("inserts reported as successful after the failed import: {reported_ok}");
    assert_eq!(
        m.read(&dst, count).await,
        vec![(20 + reported_ok).to_string()],
        "left = rows another connection sees, right = rows Tabularis reported as written"
    );
}

async fn poisoned(tag: &str) -> (My, ConnectionParams) {
    let mut m = my(tag).await;
    let dst = m.dst.clone();
    m.admin
        .execute(sqlx::raw_sql(&format!("CREATE TABLE {dst}.edits (id INT PRIMARY KEY, v INT)")))
        .await
        .unwrap();
    let path = m.dir.path().join("broken.sql");
    std::fs::write(&path, "SELECT * FROM table_that_does_not_exist;\n").unwrap();
    assert!(import(&m.rt, "dst", &path).await.is_err());
    let mut params = my_params(&dst);
    params.connection_id = Some("dst".into());
    (m, params)
}

async fn count_edits(m: &mut My) -> String {
    let dst = m.dst.clone();
    m.read(&dst, "SELECT CAST(COUNT(*) AS CHAR) FROM {db}.edits").await.remove(0)
}

/// The SQL editor's own call: a tab session, auto-commit mode.
#[tokio::test]
async fn my_after_failed_import_editor_tab() {
    use tabularis_lib::drivers::driver_trait::QuerySession;
    let (mut m, params) = poisoned("tabs").await;
    let driver = tabularis_lib::drivers::registry::get_driver("mysql").await.unwrap();
    for (n, tab) in ["tab-a", "tab-b", "tab-c", "tab-d"].iter().enumerate() {
        for i in 0..3 {
            let id = n * 10 + i;
            let outcome = driver
                .execute_query_in_session(
                    &params,
                    &format!("INSERT INTO edits VALUES ({id}, 0)"),
                    None,
                    1,
                    None,
                    Some(QuerySession { id: tab, manual_commit: false }),
                )
                .await;
            match outcome {
                Ok((_, open)) => println!("{tab} insert {id}: ok, tab reports open transaction = {open}"),
                Err(e) => println!("{tab} insert {id}: {e}"),
            }
        }
    }
    println!("EDITOR rows visible outside: {} of 12", count_edits(&mut m).await);
    for tab in ["tab-a", "tab-b", "tab-c", "tab-d"] {
        driver.release_session(tab).await;
    }
    println!("EDITOR after closing tabs: {} of 12", count_edits(&mut m).await);
    close_pool_with_id(&params, Some("dst")).await;
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert_eq!(count_edits(&mut m).await, "12", "left = rows after disconnect, right = rows the editor reported as written");
}

/// The data grid's "new row" call.
#[tokio::test]
async fn my_after_failed_import_grid_insert() {
    let (mut m, params) = poisoned("grid").await;
    let driver = tabularis_lib::drivers::registry::get_driver("mysql").await.unwrap();
    for id in 0..12 {
        let data = std::collections::HashMap::from([
            ("id".to_string(), serde_json::json!(id)),
            ("v".to_string(), serde_json::json!(0)),
        ]);
        let affected = driver
            .insert_record(&params, "edits", data, None, 1 << 20)
            .await
            .expect("insert_record");
        assert_eq!(affected, 1);
    }
    println!("GRID rows visible outside: {} of 12", count_edits(&mut m).await);
    close_pool_with_id(&params, Some("dst")).await;
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert_eq!(count_edits(&mut m).await, "12", "left = rows after disconnect, right = rows the grid reported as written");
}

#[tokio::test]
async fn my_extra_binary16() {
    let mut m = my("xbin").await;
    m.run("CREATE TABLE t (id BINARY(16) PRIMARY KEY); INSERT INTO t VALUES (X'F47AC10B58CC4372A5670E02B2C3D479')").await;
    m.check("t", "SELECT HEX(id) FROM {db}.t").await;
}

#[tokio::test]
async fn my_extra_bit_unsigned() {
    let mut m = my("xbit").await;
    m.run("CREATE TABLE t (id INT PRIMARY KEY, b BIT(8), w BIT(64), u BIGINT UNSIGNED, e ENUM('a','b c'), s SET('x','y'), y YEAR); INSERT INTO t VALUES (1, b'10100101', b'1111111111111111111111111111111111111111111111111111111111111111', 18446744073709551615, 'b c', 'x,y', 2026), (2, b'0', NULL, 0, 'a', '', 1901)").await;
    m.check("t", "SELECT CONCAT_WS('|', id, HEX(b), IFNULL(HEX(w),'N'), u, e, s, y) FROM {db}.t ORDER BY id").await;
}

#[tokio::test]
async fn my_extra_names_composite_empty() {
    let mut m = my("xname").await;
    m.run("CREATE TABLE `order` (`select` INT, `a col` INT, `key` VARCHAR(10), PRIMARY KEY (`select`, `a col`)); INSERT INTO `order` VALUES (1,2,'x'); CREATE TABLE nothing (id INT PRIMARY KEY)").await;
    let (src, dst) = (m.src.clone(), m.dst.clone());
    let sql = "SELECT CONCAT_WS('|', `select`, `a col`, `key`) FROM {db}.`order`";
    let original = m.read(&src, sql).await;
    let path = m.dir.path().join("dump.sql");
    dump(&m.rt, "src", &path, None).await;
    import(&m.rt, "dst", &path).await.expect("import");
    assert_eq!(m.read(&dst, sql).await, original);
    let empty = m.read(&dst, "SELECT CAST(COUNT(*) AS CHAR) FROM {db}.nothing").await;
    assert_eq!(empty, vec!["0".to_string()]);
}

// ---------------------------------------------------------------- SQLite

fn lite_params(path: &Path) -> ConnectionParams {
    ConnectionParams {
        driver: "sqlite".into(),
        database: DatabaseSelection::Single(path.to_string_lossy().into_owned()),
        ..Default::default()
    }
}

struct Lite {
    rt: RuntimeContext,
    src: PathBuf,
    dst: PathBuf,
    ctl: PathBuf,
    dir: tempfile::TempDir,
}

async fn open(path: &Path) -> SqliteConnection {
    SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(path).create_if_missing(true))
        .await
        .unwrap()
}

async fn lite_run(path: &Path, sql: &str) {
    let mut c = open(path).await;
    c.execute(sqlx::raw_sql(sql)).await.unwrap_or_else(|e| panic!("fixture: {e}: {sql}"));
    c.close().await.unwrap();
}

async fn lite_read(path: &Path, sql: &str) -> Vec<String> {
    let mut c = open(path).await;
    let rows = c
        .fetch_all(sqlx::raw_sql(sql))
        .await
        .unwrap_or_else(|e| panic!("read: {e}: {sql}"))
        .iter()
        .map(|r| r.try_get_unchecked::<String, _>(0).unwrap())
        .collect();
    c.close().await.unwrap();
    rows
}

async fn lite(setup: &str) -> Lite {
    tabularis_lib::drivers::registry::register_driver(sqlite::SqliteDriver::new()).await;
    let dir = tempfile::tempdir().unwrap();
    let (src, dst, ctl) = (dir.path().join("src.db"), dir.path().join("dst.db"), dir.path().join("ctl.db"));
    lite_run(&src, setup).await;
    lite_run(&dst, "SELECT 1").await;
    lite_run(&ctl, "SELECT 1").await;
    let rt = runtime(
        dir.path(),
        &[("src", lite_params(&src)), ("dst", lite_params(&dst)), ("ctl", lite_params(&ctl))],
    );
    Lite { rt, src, dst, ctl, dir }
}

impl Lite {
    async fn check(&self, table: &str, sql: &str) {
        let original = lite_read(&self.src, sql).await;
        match table_copy(&self.rt, "src", "ctl", table, self.dir.path()).await {
            Ok(()) => {
                let back = lite_read(&self.ctl, sql).await;
                println!("CONTROL table export/import: same={} {:?}", back == original, back);
            }
            Err(e) => println!("CONTROL table export/import FAILED: {}", short(&e)),
        }
        let path = self.dir.path().join("dump.sql");
        let file = dump(&self.rt, "src", &path, None).await;
        println!("DUMP FILE:\n{}", short(&file));
        if let Err(e) = import(&self.rt, "dst", &path).await {
            panic!("import of Tabularis' own dump FAILED.\noriginal: {original:?}\nerror: {}", short(&e));
        }
        let back = lite_read(&self.dst, sql).await;
        assert_eq!(back, original, "left = came back from dump+import, right = original");
    }
}

#[tokio::test]
async fn lite_control_plain_values() {
    let l = lite("CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT, b INTEGER, r REAL); INSERT INTO t VALUES (1,'it''s \\ ; -- 😀', 9223372036854775807, 0.1), (2,'',NULL,NULL), (3,NULL,NULL,NULL)").await;
    l.check("t", "SELECT id || '|' || quote(v) || '|' || quote(b) || '|' || quote(r) FROM t ORDER BY id").await;
}

#[tokio::test]
async fn lite_text_blank_and_dash_lines() {
    let l = lite("CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT); INSERT INTO t VALUES (1, 'para one' || char(10,10) || '-- not a comment' || char(10) || 'end')").await;
    l.check("t", "SELECT replace(v, char(10), '<LF>') FROM t ORDER BY id").await;
}

#[tokio::test]
async fn lite_blob() {
    let l = lite("CREATE TABLE t (id INTEGER PRIMARY KEY, v BLOB); INSERT INTO t VALUES (1, X'00FF10FE'), (2, zeroblob(20000))").await;
    l.check("t", "SELECT typeof(v) || ', ' || length(v) || ' long, ' || substr(hex(v),1,60) FROM t ORDER BY id").await;
}

#[tokio::test]
async fn lite_generated_column() {
    let l = lite("CREATE TABLE t (id INTEGER PRIMARY KEY, price INT, total INT GENERATED ALWAYS AS (price*2) STORED); INSERT INTO t (id, price) VALUES (1, 21)").await;
    l.check("t", "SELECT id || '|' || price || '|' || total FROM t ORDER BY id").await;
}

#[tokio::test]
async fn lite_fk_child_sorts_first() {
    let l = lite("CREATE TABLE orders (id INTEGER PRIMARY KEY); CREATE TABLE order_items (id INTEGER PRIMARY KEY, order_id INT REFERENCES orders(id)); INSERT INTO orders VALUES (1); INSERT INTO order_items VALUES (10, 1)").await;
    l.check("orders", "SELECT id || '' FROM orders").await;
}

/// Control for the FK case: same data, parent sorts first.
#[tokio::test]
async fn lite_fk_parent_sorts_first() {
    let l = lite("CREATE TABLE a_orders (id INTEGER PRIMARY KEY); CREATE TABLE b_items (id INTEGER PRIMARY KEY, order_id INT REFERENCES a_orders(id)); INSERT INTO a_orders VALUES (1); INSERT INTO b_items VALUES (10, 1)").await;
    l.check("a_orders", "SELECT id || '' FROM a_orders").await;
}

/// Restore only the parent table over a database whose child cascades.
#[tokio::test]
async fn lite_restore_parent_only_keeps_child_rows() {
    let setup = "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT); CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INT REFERENCES users(id) ON DELETE CASCADE); INSERT INTO users VALUES (1,'a'); INSERT INTO posts VALUES (10,1), (11,1)";
    let l = lite(setup).await;
    let path = l.dir.path().join("users.sql");
    dump(&l.rt, "src", &path, Some(vec!["users".into()])).await;
    let count = "SELECT count(*) || ' posts' FROM posts";
    let before = lite_read(&l.src, count).await;
    import(&l.rt, "src", &path).await.expect("import");
    assert_eq!(lite_read(&l.src, count).await, before, "left = after restoring `users`, right = before");
}

/// Restore a whole dump over the database it came from (the backup case).
#[tokio::test]
async fn lite_full_restore_over_itself_with_cascade() {
    let l = lite("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT); CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INT REFERENCES users(id) ON DELETE CASCADE); INSERT INTO users VALUES (1,'a'); INSERT INTO posts VALUES (10,1), (11,1)").await;
    let path = l.dir.path().join("full.sql");
    dump(&l.rt, "src", &path, None).await;
    let count = "SELECT (SELECT count(*) FROM users) || ' users, ' || (SELECT count(*) FROM posts) || ' posts'";
    let before = lite_read(&l.src, count).await;
    let result = import(&l.rt, "src", &path).await;
    println!("import result: {result:?}");
    assert_eq!(lite_read(&l.src, count).await, before, "left = after full restore, right = before");
    result.expect("import");
}

/// Same, but the parent table sorts first.
#[tokio::test]
async fn lite_full_restore_over_itself_parent_first() {
    let l = lite("CREATE TABLE a_users (id INTEGER PRIMARY KEY); CREATE TABLE b_posts (id INTEGER PRIMARY KEY, user_id INT REFERENCES a_users(id) ON DELETE CASCADE); INSERT INTO a_users VALUES (1); INSERT INTO b_posts VALUES (10,1), (11,1)").await;
    let path = l.dir.path().join("full.sql");
    dump(&l.rt, "src", &path, None).await;
    let count = "SELECT count(*) || ' posts' FROM b_posts";
    let before = lite_read(&l.src, count).await;
    import(&l.rt, "src", &path).await.expect("import");
    assert_eq!(lite_read(&l.src, count).await, before, "left = after full restore, right = before");
}

#[tokio::test]
async fn lite_views_and_triggers_are_in_the_dump() {
    let l = lite("CREATE TABLE t (id INTEGER PRIMARY KEY); CREATE VIEW vv AS SELECT id FROM t; CREATE TRIGGER tr AFTER INSERT ON t BEGIN SELECT 1; END").await;
    let path = l.dir.path().join("d.sql");
    let file = dump(&l.rt, "src", &path, None).await;
    println!("{file}");
    println!("view in dump: {}, trigger in dump: {}", file.contains("vv"), file.contains("TRIGGER"));
}

#[tokio::test]
async fn lite_csv_export_blob_is_complete() {
    let l = lite("CREATE TABLE t (id INTEGER PRIMARY KEY, v BLOB); INSERT INTO t VALUES (1, zeroblob(20000))").await;
    let mut out = Vec::new();
    run_export("sqlite", &lite_params(&l.src), "SELECT v FROM t", &mut out, ExportFormat::Csv, b',', None, |_| {})
        .await
        .expect("export");
    check_blob_csv(&out, 20000);
}
