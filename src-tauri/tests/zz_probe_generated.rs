use sqlx::mysql::{MySqlConnectOptions, MySqlSslMode};
use sqlx::{Connection, Executor, MySqlConnection, Row};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use tabularis_lib::application::database_transfers::{
    dump_database, import_database, DumpCancellationState, DumpDestination, ImportSource,
};
use tabularis_lib::drivers::mysql;
use tabularis_lib::dump_commands::DumpOptions;
use tabularis_lib::models::{ConnectionParams, ConnectionsFile, DatabaseSelection, SavedConnection};
use tabularis_lib::runtime::bootstrap::{
    bootstrap_application, install_process_prerequisites, BootstrapOptions,
};
use tabularis_lib::runtime::events::NoopRuntimeEvents;
use tabularis_lib::runtime::paths::FixedRuntimePaths;
use tabularis_lib::runtime::RuntimeContext;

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
fn runtime(dir: &Path, saved: &[(&str, ConnectionParams)]) -> RuntimeContext {
    let runtime = RuntimeContext::new(
        Arc::new(FixedRuntimePaths::new(dir.to_path_buf(), dir.to_path_buf())),
        Arc::new(NoopRuntimeEvents),
        Arc::new(NoSecrets),
    );
    let connections = saved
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
    .expect("save the test connection");
    runtime
}


async fn dump(rt: &RuntimeContext, id: &str, path: &Path, schema: Option<&str>) {
    dump_database(
        rt,
        &DumpCancellationState::default(),
        None,
        id.to_string(),
        DumpDestination::ServerPath(path.to_path_buf()),
        DumpOptions { format: None, structure: true, data: true, tables: None },
        schema.map(str::to_string),
        None,
    )
    .await
    .expect("dump");
    for line in std::fs::read_to_string(path).unwrap().lines() {
        println!("PROBE dump| {line}");
    }
}

async fn restore(rt: &RuntimeContext, id: &str, path: &Path, schema: Option<&str>) -> Result<(), String> {
    import_database(
        rt,
        &DumpCancellationState::default(),
        None,
        id.to_string(),
        ImportSource::ServerPath(path.to_path_buf()),
        None,
        schema.map(str::to_string),
        false,
    )
    .await
}

/// `docker exec -i <container> <args>`, feeding `input` to it.
fn docker(container: &str, args: &[&str], input: Option<&Path>) -> (bool, String, String) {
    let stdin = match input {
        Some(path) => Stdio::from(std::fs::File::open(path).unwrap()),
        None => Stdio::null(),
    };
    let out = Command::new("docker")
        .args(["exec", "-i", container])
        .args(args)
        .stdin(stdin)
        .output()
        .expect("docker exec");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).trim().replace("mysql: [Warning] Using a password on the command line interface is insecure.", ""),
    )
}

async fn count(connection: &mut MySqlConnection, database: &str, table: &str) -> String {
    let sql = format!("SELECT CAST(COUNT(*) AS CHAR) FROM {database}.{table}");
    match connection.fetch_one(sqlx::raw_sql(&sql)).await {
        Ok(row) => row.try_get::<String, _>(0).unwrap(),
        Err(error) => format!("unreadable ({error})"),
    }
}

#[tokio::test]
#[ignore]
async fn mysql_generated() {
    let image = std::env::var("PROBE_IMAGE").unwrap();
    let maria = image.starts_with("mariadb");
    let (cli, dumper) = if maria { ("mariadb", "mariadb-dump") } else { ("mysql", "mysqldump") };
    let options = MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(33060)
        .username("root")
        .password("password")
        .ssl_mode(MySqlSslMode::Required);
    let mut connection = MySqlConnection::connect_with(&options).await.expect("connect");
    let row = connection
        .fetch_one(sqlx::raw_sql("SELECT CAST(VERSION() AS CHAR), CAST(@@GLOBAL.sql_mode AS CHAR)"))
        .await
        .unwrap();
    println!(
        "PROBE server {image} version={} sql_mode={}",
        row.get::<String, _>(0),
        row.get::<String, _>(1)
    );
    tabularis_lib::drivers::registry::register_driver(mysql::MysqlDriver::new()).await;

    let mut app_results = Vec::new();
    for kind in ["VIRTUAL", "STORED"] {
        let k = kind.to_lowercase();
        let src = format!("src_{k}");
        let targets = ["app", "cli", "cliloose", "native"].map(|t| format!("{t}_{k}"));
        for database in targets.iter().chain([&src]) {
            execute(&mut connection, &format!("CREATE DATABASE {database}")).await;
        }
        execute(
            &mut connection,
            &format!(
                "CREATE TABLE {src}.items (id INT PRIMARY KEY, price INT NOT NULL, qty INT NOT NULL, \
                 total INT GENERATED ALWAYS AS (price * qty) {kind}); \
                 INSERT INTO {src}.items (id, price, qty) VALUES (1, 10, 2), (2, 5, 3); \
                 CREATE TABLE {src}.z_plain (id INT PRIMARY KEY); INSERT INTO {src}.z_plain VALUES (1), (2), (3)"
            ),
        )
        .await;
        let params = ConnectionParams {
            driver: "mysql".into(),
            host: Some("127.0.0.1".into()),
            port: Some(33060),
            username: Some("root".into()),
            password: Some("password".into()),
            database: DatabaseSelection::Single(src.clone()),
            ssl_mode: Some("required".into()),
            ..Default::default()
        };
        let temp = tempfile::tempdir().unwrap();
        let rt = runtime(temp.path(), &[("mysql", params)]);
        let file = temp.path().join("dump.sql");
        dump(&rt, "mysql", &file, None).await;
        if let Ok(dir) = std::env::var("PROBE_OUT") {
            std::fs::copy(&file, format!("{dir}/app-{k}.sql")).unwrap();
        }

        let result = restore(&rt, "mysql", &file, Some(&targets[0])).await;
        println!("PROBE {kind} app-import (empty db): {result:?}");
        println!(
            "PROBE {kind} app-import rows: items={} z_plain={}",
            count(&mut connection, &targets[0], "items").await,
            count(&mut connection, &targets[0], "z_plain").await
        );

        for (target, mode) in [(&targets[1], None), (&targets[2], Some("--init-command=SET SESSION sql_mode=''"))] {
            let mut args = vec![cli, "-h127.0.0.1", "-uroot", "-ppassword"];
            args.extend(mode);
            args.push(target);
            let (ok, _, err) = docker("db", &args, Some(&file));
            println!("PROBE {kind} cli-restore mode={} ok={ok} err={err}", mode.unwrap_or("default"));
            println!(
                "PROBE {kind} cli-restore rows: items={} z_plain={}",
                count(&mut connection, target, "items").await,
                count(&mut connection, target, "z_plain").await
            );
        }

        let (ok, native, err) = docker("db", &[dumper, "-h127.0.0.1", "-uroot", "-ppassword", &src], None);
        assert!(ok, "native dump failed: {err}");
        let native_file = temp.path().join("native.sql");
        std::fs::write(&native_file, &native).unwrap();
        for line in native.lines().filter(|l| l.contains("GENERATED") || l.starts_with("INSERT")) {
            println!("PROBE {kind} native| {line}");
        }
        let (ok, _, err) = docker("db", &[cli, "-h127.0.0.1", "-uroot", "-ppassword", &targets[3]], Some(&native_file));
        println!(
            "PROBE {kind} native-control ok={ok} err={err} items={} z_plain={}",
            count(&mut connection, &targets[3], "items").await,
            count(&mut connection, &targets[3], "z_plain").await
        );

        // Restoring over the database the dump came from.
        let over = restore(&rt, "mysql", &file, None).await;
        println!("PROBE {kind} app-import (over source): {over:?}");
        println!(
            "PROBE {kind} source rows after: items={} z_plain={}",
            count(&mut connection, &src, "items").await,
            count(&mut connection, &src, "z_plain").await
        );
        app_results.push(result);
    }
    assert!(app_results.iter().all(Result::is_err), "not reproduced: {app_results:?}");
}

#[tokio::test]
#[ignore]
async fn sqlite_generated() {
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    tabularis_lib::drivers::registry::register_driver(
        tabularis_lib::drivers::sqlite::SqliteDriver::new(),
    )
    .await;
    let temp = tempfile::tempdir().unwrap();
    let (src, dst) = (temp.path().join("src.db"), temp.path().join("dst.db"));
    let open = |path: &Path| {
        SqlitePoolOptions::new().connect_with(SqliteConnectOptions::new().filename(path).create_if_missing(true))
    };
    let pool = open(&src).await.unwrap();
    pool.execute(sqlx::raw_sql(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, price INT, v INT GENERATED ALWAYS AS (price * 2) VIRTUAL, \
         s INT GENERATED ALWAYS AS (price * 3) STORED); INSERT INTO items (id, price) VALUES (1, 10), (2, 5)",
    ))
    .await
    .unwrap();
    let target = open(&dst).await.unwrap();
    let params = |path: &Path| ConnectionParams {
        driver: "sqlite".into(),
        database: DatabaseSelection::Single(path.to_string_lossy().into()),
        ..Default::default()
    };
    let rt = runtime(temp.path(), &[("src", params(&src)), ("dst", params(&dst))]);
    let file = temp.path().join("dump.sql");
    dump(&rt, "src", &file, None).await;
    let result = restore(&rt, "dst", &file, None).await;
    let n: i64 = sqlx::query("SELECT COUNT(*) FROM items").fetch_one(&target).await.map(|r| r.get(0)).unwrap_or(-1);
    println!("PROBE sqlite app-import: {result:?} rows={n}");
    result.expect("sqlite restore");
}

#[tokio::test]
#[ignore]
async fn postgres_generated() {
    let psql = |database: &str, args: &[&str], input: Option<&Path>| {
        let mut all = vec!["psql", "-U", "postgres", "-d", database, "-At", "-v", "ON_ERROR_STOP=1"];
        all.extend_from_slice(args);
        docker("pg", &all, input)
    };
    let q = |database: &str, sql: &str| {
        let (ok, out, err) = psql(database, &["-c", sql], None);
        if ok { out.trim().to_string() } else { format!("error: {err}") }
    };
    println!("PROBE pg version={}", q("testdb", "SHOW server_version"));
    q("testdb", "CREATE SCHEMA g; CREATE TABLE g.items (id int PRIMARY KEY, price int, total int GENERATED ALWAYS AS (price * 2) STORED); \
        INSERT INTO g.items (id, price) VALUES (1, 10), (2, 5)");

    let temp = tempfile::tempdir().unwrap();
    let plugins = temp.path().join("plugins").join("postgresql");
    std::fs::create_dir_all(&plugins).unwrap();
    for entry in std::fs::read_dir(std::env::var("PROBE_PG_PLUGIN").unwrap()).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), plugins.join(entry.file_name())).unwrap();
        }
    }
    let params = ConnectionParams {
        driver: "postgresql".into(),
        host: Some("127.0.0.1".into()),
        port: Some(54320),
        username: Some("postgres".into()),
        password: Some("password".into()),
        database: DatabaseSelection::Single("testdb".into()),
        ssl_mode: Some("disable".into()),
        ..Default::default()
    };
    let rt = runtime(temp.path(), &[("pg", params)]);
    install_process_prerequisites();
    bootstrap_application(
        rt.clone(),
        BootstrapOptions { load_external_plugins: true, run_connection_migrations: false },
    )
    .await
    .expect("bootstrap");
    println!("PROBE pg source column before: {}", q("testdb", "SELECT is_generated || ' ' || coalesce(generation_expression, '-') FROM information_schema.columns WHERE table_schema = 'g' AND column_name = 'total'"));
    let file = temp.path().join("dump.sql");
    dump(&rt, "pg", &file, Some("g")).await;

    for database in ["cli", "native"] {
        q("testdb", &format!("CREATE DATABASE {database}"));
    }
    q("cli", "CREATE SCHEMA g");
    let (ok, _, err) = psql("cli", &[], Some(&file));
    println!("PROBE pg psql-restore ok={ok} err={err} rows={}", q("cli", "SELECT count(*) FROM g.items"));
    let (ok, native, err) = docker("pg", &["pg_dump", "-U", "postgres", "-n", "g", "testdb"], None);
    assert!(ok, "pg_dump failed: {err}");
    let native_file = temp.path().join("native.sql");
    std::fs::write(&native_file, native).unwrap();
    let (ok, _, err) = psql("native", &[], Some(&native_file));
    println!("PROBE pg native-control ok={ok} err={err} rows={}", q("native", "SELECT count(*) FROM g.items"));

    let result = restore(&rt, "pg", &file, None).await;
    println!("PROBE pg app-import (over source): {result:?}");
    println!("PROBE pg source column after app-import: {}", q("testdb", "SELECT is_generated || ' ' || coalesce(generation_expression, '-') FROM information_schema.columns WHERE table_schema = 'g' AND column_name = 'total'"));
    for database in ["cli", "native"] {
        println!("PROBE pg column in {database}: {}", q(database, "SELECT is_generated || ' ' || coalesce(generation_expression, '-') FROM information_schema.columns WHERE table_schema = 'g' AND column_name = 'total'"));
    }
    println!("PROBE pg source rows after: {}", q("testdb", "SELECT count(*) FROM g.items"));
    tabularis_lib::drivers::registry::shutdown_external_drivers().await;
}
