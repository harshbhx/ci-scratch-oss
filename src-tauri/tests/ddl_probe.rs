//! Research probe: does a column edit or "Generate SQL" keep the parts the user
//! did not touch? Phase 1 reads metadata with the app's driver, the web UI code
//! builds the payloads (tests/utils/zz_ddl_probe.test.ts), phase 3 applies them.

use serde_json::{json, Value};
use sqlx::mysql::{MySqlConnectOptions, MySqlSslMode};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Connection, Executor, MySqlConnection, Row, SqliteConnection};
use tabularis_lib::drivers::driver_trait::DatabaseDriver;
use tabularis_lib::drivers::mysql::MysqlDriver;
use tabularis_lib::drivers::sqlite::SqliteDriver;
use tabularis_lib::models::{ColumnDefinition, ConnectionParams, DatabaseSelection};

fn engine() -> String {
    std::env::var("DDL_ENGINE").expect("DDL_ENGINE")
}
fn is_sqlite() -> bool {
    engine() == "sqlite"
}
fn is_mariadb() -> bool {
    engine() == "mariadb"
}
const DIR: &str = "/tmp/ddl";

// ---------- cases ----------

/// (case, column definition) for the Modify Column rename. MySQL / MariaDB.
const EDITS: &[(&str, &str)] = &[
    ("control_varchar", "v VARCHAR(20) NOT NULL DEFAULT 'new' COMMENT 'keep'"),
    ("control_on_update", "v TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP"),
    ("varbinary_default", "v VARBINARY(32) NOT NULL DEFAULT 'abc'"),
    ("binary_default", "v BINARY(4) NOT NULL DEFAULT 'a'"),
    ("invisible", "v INT NULL INVISIBLE"),
    ("invisible_on_update", "v TIMESTAMP NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP INVISIBLE"),
    ("check_column", "v INT NULL CHECK (v > 0)"),
    ("json_column", "v JSON NULL"),
    ("enum_escapes", "v ENUM('a\\\\b','it''s','Mixed','l1\\nl2') NOT NULL DEFAULT 'Mixed'"),
    ("json_comment", "v JSON NULL"),
    ("varbinary_empty_default", "v VARBINARY(32) NOT NULL DEFAULT ''"),
    ("auto_increment", "v INT NOT NULL AUTO_INCREMENT, UNIQUE KEY uk (v)"),
    ("expression_default", "v VARCHAR(36) NOT NULL DEFAULT (uuid())"),
    ("control_varbinary_no_default", "v VARBINARY(32) NULL"),
    ("zerofill", "v INT(6) UNSIGNED ZEROFILL NOT NULL DEFAULT 7"),
    ("decimal_unsigned", "v DECIMAL(12,4) UNSIGNED NULL DEFAULT 1.5"),
    ("datetime_fsp", "v DATETIME(6) NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6)"),
];

/// (case, statements) for Generate SQL. The last table named in each case and
/// all before it are generated, in this order. MySQL / MariaDB.
fn gen_mysql() -> Vec<(&'static str, Vec<&'static str>, Vec<&'static str>)> {
    vec![
        ("control", vec!["CREATE TABLE t (id INT NOT NULL PRIMARY KEY, n INT NOT NULL DEFAULT 5, name VARCHAR(50), KEY k_name (name))"], vec!["t"]),
        ("fk_actions", vec![
            "CREATE TABLE p (id INT NOT NULL PRIMARY KEY)",
            "CREATE TABLE c (id INT NOT NULL PRIMARY KEY, pid INT NULL, KEY fk_c_p (pid), CONSTRAINT fk_c_p FOREIGN KEY (pid) REFERENCES p (id) ON DELETE CASCADE ON UPDATE SET NULL)",
        ], vec!["p", "c"]),
        ("unsigned", vec!["CREATE TABLE t (id INT UNSIGNED NOT NULL PRIMARY KEY, total BIGINT UNSIGNED NOT NULL, price DECIMAL(10,2) UNSIGNED)"], vec!["t"]),
        ("precision", vec!["CREATE TABLE t (id INT NOT NULL PRIMARY KEY, seen DATETIME(6), flags BIT(8), flag TINYINT(1))"], vec!["t"]),
        ("empty_default", vec!["CREATE TABLE t (id INT NOT NULL PRIMARY KEY, s VARCHAR(10) NOT NULL DEFAULT '')"], vec!["t"]),
        ("on_update", vec!["CREATE TABLE t (id INT NOT NULL PRIMARY KEY, ts TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP)"], vec!["t"]),
        ("generated", vec!["CREATE TABLE t (id INT NOT NULL PRIMARY KEY, price INT, total INT GENERATED ALWAYS AS (price * 2) STORED)"], vec!["t"]),
        ("text_default", vec!["CREATE TABLE t (id INT NOT NULL PRIMARY KEY, s VARCHAR(10) DEFAULT 'new')"], vec!["t"]),
        ("digits_text_default", vec!["CREATE TABLE t (id INT NOT NULL PRIMARY KEY, s VARCHAR(10) DEFAULT '007')"], vec!["t"]),
        ("enum_digit_default", vec!["CREATE TABLE t (id INT NOT NULL PRIMARY KEY, s ENUM('0','1') NOT NULL DEFAULT '1')"], vec!["t"]),
        ("uuid_default", vec!["CREATE TABLE t (id INT NOT NULL PRIMARY KEY, s VARCHAR(36) DEFAULT (uuid()))"], vec!["t"]),
        ("prefix_unique", vec!["CREATE TABLE t (id INT NOT NULL PRIMARY KEY, email VARCHAR(255), UNIQUE KEY u_email (email(5)))"], vec!["t"]),
    ]
}

/// (case, setup, tables, probes). Each probe runs on the original and on the
/// database rebuilt from the generated SQL; queries return one text column.
type LiteCase = (&'static str, Vec<&'static str>, Vec<&'static str>, Vec<&'static str>);
fn gen_lite() -> Vec<LiteCase> {
    vec![
        ("control", vec!["CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT NOT NULL DEFAULT 'x')"], vec!["t"],
         vec!["INSERT INTO t (id) VALUES (1)", "SELECT name FROM t"]),
        ("fk_actions", vec![
            "CREATE TABLE p (id INTEGER PRIMARY KEY)",
            "CREATE TABLE c (id INTEGER PRIMARY KEY, pid INTEGER REFERENCES p(id) ON DELETE CASCADE ON UPDATE CASCADE)",
         ], vec!["p", "c"],
         vec!["SELECT on_delete || '/' || on_update FROM pragma_foreign_key_list('c')"]),
        ("autoincrement", vec!["CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT, v TEXT)"], vec!["t"],
         vec!["INSERT INTO t (v) VALUES ('a')", "INSERT INTO t (v) VALUES ('b')", "DELETE FROM t WHERE id = 2", "INSERT INTO t (v) VALUES ('c')", "SELECT CAST(max(id) AS TEXT) FROM t"]),
        ("partial_unique", vec!["CREATE TABLE t (id INTEGER PRIMARY KEY, email TEXT, deleted INTEGER)", "CREATE UNIQUE INDEX u_live ON t (email) WHERE deleted = 0"], vec!["t"],
         vec!["INSERT INTO t VALUES (1,'a',1)", "INSERT INTO t VALUES (2,'a',1)", "SELECT CAST(count(*) AS TEXT) FROM t"]),
        ("generated", vec!["CREATE TABLE t (id INTEGER PRIMARY KEY, price INTEGER, total INTEGER GENERATED ALWAYS AS (price * 2) STORED)"], vec!["t"],
         vec!["INSERT INTO t (id, price) VALUES (1, 21)", "SELECT coalesce(total,'NULL') || '' FROM t"]),
        ("check", vec!["CREATE TABLE t (id INTEGER PRIMARY KEY, age INTEGER CHECK (age >= 0))"], vec!["t"],
         vec!["INSERT INTO t VALUES (1,-1)", "SELECT CAST(count(*) AS TEXT) FROM t"]),
        ("collate", vec!["CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT COLLATE NOCASE)"], vec!["t"],
         vec!["INSERT INTO t VALUES (1,'Abc')", "SELECT CAST(count(*) AS TEXT) FROM t WHERE name = 'abc'"]),
        ("without_rowid", vec!["CREATE TABLE t (k TEXT PRIMARY KEY, v TEXT) WITHOUT ROWID"], vec!["t"],
         vec!["SELECT CAST(wr AS TEXT) FROM pragma_table_list WHERE name='t'", "INSERT INTO t VALUES (NULL,'x')"]),
        ("strict", vec!["CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER) STRICT"], vec!["t"],
         vec!["INSERT INTO t VALUES (1,'abc')", "SELECT typeof(n) FROM t"]),
        ("unique_constraint", vec!["CREATE TABLE t (id INTEGER PRIMARY KEY, email TEXT UNIQUE)"], vec!["t"],
         vec!["INSERT INTO t VALUES (1,'a')", "INSERT INTO t VALUES (2,'a')", "SELECT CAST(count(*) AS TEXT) FROM t"]),
        ("expression_default", vec!["CREATE TABLE t (id INTEGER PRIMARY KEY, at TEXT DEFAULT (datetime('now')))"], vec!["t"],
         vec!["INSERT INTO t (id) VALUES (1)", "SELECT CAST(length(at) AS TEXT) FROM t"]),
    ]
}

// ---------- connections ----------

fn my_env() -> (String, u16) {
    ("127.0.0.1".into(), 3306)
}
async fn my_raw(db: Option<&str>) -> MySqlConnection {
    let (h, p) = my_env();
    let mut o = MySqlConnectOptions::new().host(&h).port(p).username("root").password("root").ssl_mode(MySqlSslMode::Preferred);
    if let Some(db) = db {
        o = o.database(db);
    }
    MySqlConnection::connect_with(&o).await.expect("connect")
}
fn my_params(db: &str) -> ConnectionParams {
    let (h, p) = my_env();
    ConnectionParams {
        driver: "mysql".into(),
        host: Some(h),
        port: Some(p),
        username: Some("root".into()),
        password: Some("root".into()),
        database: DatabaseSelection::Single(db.into()),
        ssl_mode: Some("preferred".into()),
        ..Default::default()
    }
}
fn lite_params(path: &str) -> ConnectionParams {
    ConnectionParams {
        driver: "sqlite".into(),
        database: DatabaseSelection::Single(path.into()),
        ..Default::default()
    }
}
async fn lite_raw(path: &str) -> SqliteConnection {
    let o = SqliteConnectOptions::new().filename(path).create_if_missing(true).foreign_keys(true);
    SqliteConnection::connect_with(&o).await.expect("sqlite")
}
async fn exec(c: &mut MySqlConnection, sql: &str) -> Result<(), String> {
    c.execute(sqlx::raw_sql(sql)).await.map(|_| ()).map_err(|e| e.to_string())
}
async fn show_create(c: &mut MySqlConnection, table: &str) -> String {
    let sql = format!("SHOW CREATE TABLE `{table}`");
    let row = c.fetch_one(sqlx::raw_sql(&sql)).await.expect("show create");
    let s: String = row
        .try_get::<String, _>(1)
        .unwrap_or_else(|_| String::from_utf8_lossy(&row.try_get::<Vec<u8>, _>(1).unwrap()).into_owned());
    s
}
async fn fresh_db(name: &str) {
    let mut c = my_raw(None).await;
    exec(&mut c, &format!("DROP DATABASE IF EXISTS `{name}`")).await.unwrap();
    exec(&mut c, &format!("CREATE DATABASE `{name}`")).await.unwrap();
}

// ---------- phase 1 ----------

async fn meta<D: DatabaseDriver>(d: &D, p: &ConnectionParams, table: &str) -> Value {
    json!({
        "name": table,
        "columns": d.get_columns(p, table, None).await.expect("columns"),
        "foreignKeys": d.get_foreign_keys(p, table, None).await.expect("fks"),
        "indexes": d.get_indexes(p, table, None).await.expect("indexes"),
    })
}

#[tokio::test]
#[ignore]
async fn phase1_dump() {
    std::fs::create_dir_all(DIR).unwrap();
    let mut edit = serde_json::Map::new();
    let mut gen = serde_json::Map::new();
    let (caps, types);
    if is_sqlite() {
        let d = SqliteDriver::new();
        caps = serde_json::to_value(&d.manifest().capabilities).unwrap();
        types = serde_json::to_value(d.get_data_types()).unwrap();
        for (case, setup, tables, _) in gen_lite() {
            let path = format!("{DIR}/{case}.db");
            let _ = std::fs::remove_file(&path);
            let mut c = lite_raw(&path).await;
            for s in &setup {
                c.execute(sqlx::raw_sql(s)).await.expect("setup");
            }
            c.close().await.unwrap();
            let p = lite_params(&path);
            let mut metas = vec![];
            for t in &tables {
                metas.push(meta(&d, &p, t).await);
            }
            gen.insert(case.into(), Value::Array(metas));
        }
    } else {
        let d = MysqlDriver::new();
        caps = serde_json::to_value(&d.manifest().capabilities).unwrap();
        types = serde_json::to_value(d.get_data_types()).unwrap();
        for (case, def) in EDITS {
            let db = format!("edit_{case}");
            fresh_db(&db).await;
            let mut c = my_raw(Some(&db)).await;
            if let Err(e) = exec(&mut c, &format!("CREATE TABLE t (id INT NOT NULL PRIMARY KEY, {def}, z INT)")).await {
                println!("SETUP REJECTED {case}: {e}");
                continue;
            }
            let bad = match *case {
                "check_column" => Some("INSERT INTO t (id, v) VALUES (99, -5)"),
                "json_column" => Some("INSERT INTO t (id, v) VALUES (99, 'not json')"),
                _ => None,
            };
            if let Some(bad) = bad {
                let r = exec(&mut c, bad).await;
                println!("CONTROL before the edit, {case}: {r:?}");
                assert!(r.is_err(), "control: bad value accepted before the edit");
            }
            if *case == "varbinary_default" {
                exec(&mut c, "INSERT INTO t (id) VALUES (99)").await.unwrap();
                let row = c.fetch_one(sqlx::raw_sql("SELECT HEX(v) FROM t WHERE id=99")).await.unwrap();
                let hex: String = row.try_get::<String, _>(0).unwrap_or_else(|_| String::from_utf8_lossy(&row.try_get::<Vec<u8>, _>(0).unwrap()).into_owned());
                println!("CONTROL before the edit, new row HEX(v) = {hex}");
                assert_eq!(hex, "616263");
            }
            let cols = d.get_columns(&my_params(&db), "t", None).await.expect("columns");
            let col = cols.iter().find(|c| c.name == "v").unwrap();
            edit.insert((*case).into(), serde_json::to_value(col).unwrap());
        }
        for (case, setup, tables) in gen_mysql() {
            let db = format!("src_{case}");
            fresh_db(&db).await;
            let mut c = my_raw(Some(&db)).await;
            for s in &setup {
                exec(&mut c, s).await.expect("setup");
            }
            let p = my_params(&db);
            let mut metas = vec![];
            for t in &tables {
                metas.push(meta(&d, &p, t).await);
            }
            gen.insert(case.into(), Value::Array(metas));
        }
    }
    let out = json!({"capabilities": caps, "dataTypes": types, "edit": edit, "gen": gen});
    std::fs::write(format!("{DIR}/in.json"), serde_json::to_string_pretty(&out).unwrap()).unwrap();
}

// ---------- phase 3 ----------

fn from_ui() -> Value {
    serde_json::from_str(&std::fs::read_to_string(format!("{DIR}/out.json")).expect("out.json")).unwrap()
}

async fn run_edit(case: &str) {
    if is_sqlite() {
        println!("SKIP (MySQL case)");
        return;
    }
    let ui = from_ui();
    let Some(e) = ui["edit"].get(case) else {
        println!("SKIP: setup rejected by this server");
        return;
    };
    let db = format!("edit_{case}");
    let mut c = my_raw(Some(&db)).await;
    let before = show_create(&mut c, "t").await;
    let old: ColumnDefinition = serde_json::from_value(e["old"].clone()).unwrap();
    let new: ColumnDefinition = serde_json::from_value(e["new"].clone()).unwrap();
    let params = my_params(&db);
    let stmts = MysqlDriver::new()
        .get_alter_column_sql_for_connection(&params, "t", old, new, None)
        .await
        .expect("alter sql");
    println!("BEFORE:\n{before}\nSQL: {stmts:?}");
    for s in &stmts {
        tabularis_lib::drivers::mysql::execute_query(&params, s, None, 1, None)
            .await
            .unwrap_or_else(|e| panic!("ALTER rejected (visible error): {e}"));
    }
    let after = show_create(&mut c, "t").await;
    println!("AFTER:\n{after}");
    if case.ends_with("_comment") {
        // The user only typed a comment.
        assert_eq!(
            after.contains("json_valid"),
            before.contains("json_valid"),
            "adding a comment changed the CHECK"
        );
        return;
    }
    assert_eq!(after, before.replace("`v`", "`v2`"), "rename changed more than the name");
}

fn statements(sql: &str) -> Vec<String> {
    sql.split(";\n")
        .map(|s| s.trim().trim_end_matches(';').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

async fn run_gen_mysql(case: &str) {
    if is_sqlite() {
        println!("SKIP (MySQL case)");
        return;
    }
    let (_, _, tables) = gen_mysql().into_iter().find(|c| c.0 == case).unwrap();
    let ui = from_ui();
    let src = format!("src_{case}");
    let dst = format!("gen_{case}");
    fresh_db(&dst).await;
    let mut a = my_raw(Some(&src)).await;
    let mut b = my_raw(Some(&dst)).await;
    let mut want = vec![];
    let mut got = vec![];
    for (i, t) in tables.iter().enumerate() {
        let sql = ui["gen"][case][i].as_str().unwrap();
        println!("GENERATED:\n{sql}");
        for s in statements(sql) {
            exec(&mut b, &s).await.unwrap_or_else(|e| panic!("generated SQL fails (visible error): {e}"));
        }
        want.push(show_create(&mut a, t).await);
        got.push(show_create(&mut b, t).await);
    }
    println!("ORIGINAL:\n{}\nREBUILT:\n{}", want.join("\n"), got.join("\n"));
    assert_eq!(got, want, "rebuilt table differs");
}

async fn lite_probe(path: &str, probes: &[&str]) -> Vec<String> {
    let mut c = lite_raw(path).await;
    let mut out = vec![];
    for p in probes {
        let r = c.fetch_all(sqlx::raw_sql(p)).await;
        out.push(match r {
            Ok(rows) => rows
                .iter()
                .map(|r| r.try_get::<String, _>(0).unwrap_or_else(|e| format!("?{e}")))
                .collect::<Vec<_>>()
                .join(","),
            Err(e) => format!("REFUSED {e}"),
        });
    }
    out
}

async fn run_gen_lite(case: &str) {
    if !is_sqlite() {
        println!("SKIP (SQLite case)");
        return;
    }
    let (_, _, tables, probes) = gen_lite().into_iter().find(|c| c.0 == case).unwrap();
    let ui = from_ui();
    let dst = format!("{DIR}/{case}.copy.db");
    let _ = std::fs::remove_file(&dst);
    let mut b = lite_raw(&dst).await;
    for i in 0..tables.len() {
        let sql = ui["gen"][case][i].as_str().unwrap();
        println!("GENERATED:\n{sql}");
        for s in statements(sql) {
            b.execute(sqlx::raw_sql(&s)).await.unwrap_or_else(|e| panic!("generated SQL fails (visible error): {e}"));
        }
    }
    b.close().await.unwrap();
    let want = lite_probe(&format!("{DIR}/{case}.db"), &probes).await;
    let got = lite_probe(&dst, &probes).await;
    println!("PROBES {probes:?}\nORIGINAL {want:?}\nREBUILT  {got:?}");
    assert_eq!(got, want, "rebuilt table behaves differently");
}

/// The Create Table dialog with "NOT NULL" ticked on a TEXT primary key.
#[tokio::test]
async fn lite_create_text_pk_not_null() {
    if !is_sqlite() {
        println!("SKIP (SQLite case)");
        return;
    }
    let ui = from_ui();
    let cols: Vec<ColumnDefinition> = serde_json::from_value(ui["createTextPk"].clone()).unwrap();
    let stmts = SqliteDriver::new().get_create_table_sql("made", cols, None).await.unwrap();
    println!("SQL: {stmts:?}");
    let path = format!("{DIR}/created.db");
    let _ = std::fs::remove_file(&path);
    let mut c = lite_raw(&path).await;
    for s in &stmts {
        c.execute(sqlx::raw_sql(s)).await.unwrap();
    }
    c.close().await.unwrap();
    let got = lite_probe(&path, &["INSERT INTO made VALUES (NULL, 'x')"]).await;
    println!("{got:?}");
    assert!(got[0].starts_with("REFUSED"), "NULL accepted in a NOT NULL key");
}

/// Control for the only SQLite column edit (rename).
#[tokio::test]
async fn lite_rename_keeps_everything() {
    if !is_sqlite() {
        println!("SKIP (SQLite case)");
        return;
    }
    let path = format!("{DIR}/rename.db");
    let _ = std::fs::remove_file(&path);
    let mut c = lite_raw(&path).await;
    for s in [
        "CREATE TABLE t (k TEXT PRIMARY KEY, v TEXT NOT NULL COLLATE NOCASE CHECK (length(v) > 0)) WITHOUT ROWID, STRICT",
        "CREATE INDEX i ON t (v DESC) WHERE v <> 'z'",
        "CREATE TRIGGER tr AFTER INSERT ON t BEGIN SELECT new.v; END",
    ] {
        c.execute(sqlx::raw_sql(s)).await.unwrap();
    }
    let dump = "SELECT group_concat(sql, ';') FROM (SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name)";
    c.close().await.unwrap();
    let before = lite_probe(&path, &[dump]).await;
    let col = |name: &str| ColumnDefinition {
        name: name.into(),
        data_type: "TEXT".into(),
        is_nullable: false,
        is_pk: false,
        is_auto_increment: false,
        default_value: None,
        comment: None,
        on_update: None,
    };
    let params = lite_params(&path);
    for s in SqliteDriver::new().get_alter_column_sql("t", col("v"), col("v2"), None).await.unwrap() {
        tabularis_lib::drivers::sqlite::execute_query(&params, &s, None, 1).await.unwrap();
    }
    let after = lite_probe(&path, &[dump]).await;
    println!("BEFORE {before:?}\nAFTER {after:?}");
    for keep in ["COLLATE NOCASE", "CHECK", "WITHOUT ROWID", "STRICT", "DESC", "WHERE", "TRIGGER"] {
        assert!(after[0].contains(keep), "lost {keep}");
    }
}

macro_rules! cases {
    ($run:ident: $($name:ident => $case:literal),* $(,)?) => {
        $(#[tokio::test] async fn $name() { $run($case).await })*
    };
}
cases!(run_edit:
    edit_control_varchar => "control_varchar",
    edit_control_on_update => "control_on_update",
    edit_varbinary_default => "varbinary_default",
    edit_binary_default => "binary_default",
    edit_invisible => "invisible",
    edit_invisible_on_update => "invisible_on_update",
    edit_check_column => "check_column",
    edit_json_column => "json_column",
    edit_json_comment => "json_comment",
    edit_varbinary_empty_default => "varbinary_empty_default",
    edit_auto_increment => "auto_increment",
    edit_expression_default => "expression_default",
    edit_control_varbinary_no_default => "control_varbinary_no_default",
    edit_enum_escapes => "enum_escapes",
    edit_zerofill => "zerofill",
    edit_decimal_unsigned => "decimal_unsigned",
    edit_datetime_fsp => "datetime_fsp",
);
cases!(run_gen_mysql:
    my_gen_control => "control",
    my_gen_fk_actions => "fk_actions",
    my_gen_unsigned => "unsigned",
    my_gen_precision => "precision",
    my_gen_empty_default => "empty_default",
    my_gen_on_update => "on_update",
    my_gen_generated => "generated",
    my_gen_prefix_unique => "prefix_unique",
    my_gen_text_default => "text_default",
    my_gen_digits_text_default => "digits_text_default",
    my_gen_enum_digit_default => "enum_digit_default",
    my_gen_uuid_default => "uuid_default",
);
cases!(run_gen_lite:
    lite_gen_control => "control",
    lite_gen_fk_actions => "fk_actions",
    lite_gen_autoincrement => "autoincrement",
    lite_gen_partial_unique => "partial_unique",
    lite_gen_generated => "generated",
    lite_gen_check => "check",
    lite_gen_collate => "collate",
    lite_gen_without_rowid => "without_rowid",
    lite_gen_strict => "strict",
    lite_gen_unique_constraint => "unique_constraint",
    lite_gen_expression_default => "expression_default",
);

// What the changed definition does to new rows (runs after the edit_ tests).
async fn insert_then_read(case: &str, insert: &str, read: &str) -> Result<String, String> {
    let mut c = my_raw(Some(&format!("edit_{case}"))).await;
    exec(&mut c, insert).await?;
    let row = c.fetch_one(sqlx::raw_sql(read)).await.map_err(|e| e.to_string())?;
    Ok(row
        .try_get::<String, _>(0)
        .unwrap_or_else(|_| String::from_utf8_lossy(&row.try_get::<Vec<u8>, _>(0).unwrap()).into_owned()))
}

#[tokio::test]
async fn effect_varbinary_default_new_row() {
    if is_sqlite() {
        println!("SKIP (MySQL case)");
        return;
    }
    let got = insert_then_read("varbinary_default", "INSERT INTO t (id) VALUES (1)", "SELECT HEX(v2) FROM t WHERE id=1").await;
    println!("new row after rename, HEX(v2) = {got:?} (before the rename: 616263)");
    assert_eq!(got.as_deref(), Ok("616263"));
}

#[tokio::test]
async fn effect_json_column_rejects_text() {
    if is_sqlite() {
        println!("SKIP (MySQL case)");
        return;
    }
    let got = insert_then_read("json_column", "INSERT INTO t (id, v2) VALUES (1, 'not json')", "SELECT v2 FROM t WHERE id=1").await;
    println!("insert of non-JSON after rename: {got:?}");
    assert!(got.is_err(), "non-JSON text accepted");
}

#[tokio::test]
async fn effect_check_column_rejects_negative() {
    if !is_mariadb() {
        println!("SKIP (MariaDB case; MySQL refuses the rename)");
        return;
    }
    let got = insert_then_read("check_column", "INSERT INTO t (id, v2) VALUES (1, -5)", "SELECT CAST(v2 AS CHAR) FROM t WHERE id=1").await;
    println!("insert of -5 after rename: {got:?}");
    assert!(got.is_err(), "-5 accepted despite CHECK (v > 0)");
}

/// Does the proposed fix (RENAME COLUMN) keep a column CHECK?
#[tokio::test]
async fn fix_idea_rename_column_keeps_check() {
    if is_sqlite() {
        println!("SKIP (MySQL case)");
        return;
    }
    fresh_db("fix_rename").await;
    let mut c = my_raw(Some("fix_rename")).await;
    exec(&mut c, "CREATE TABLE t (id INT PRIMARY KEY, v JSON NULL)").await.unwrap();
    exec(&mut c, "ALTER TABLE t RENAME COLUMN v TO v2").await.unwrap();
    println!("{}", show_create(&mut c, "t").await);
    assert!(exec(&mut c, "INSERT INTO t VALUES (1, 'not json')").await.is_err());
}
