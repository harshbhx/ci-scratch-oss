use sqlx::mysql::{MySqlConnectOptions, MySqlSslMode};
use sqlx::{Connection, Executor, MySqlConnection, Row};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tabularis_lib::application::database_transfers::{
    cancel_job, import_database, DumpCancellationState, ImportSource, JobKind,
};
use tabularis_lib::drivers::mysql;
use tabularis_lib::models::{ConnectionParams, ConnectionsFile, DatabaseSelection, SavedConnection};
use tabularis_lib::runtime::events::NoopRuntimeEvents;
use tabularis_lib::runtime::paths::FixedRuntimePaths;
use tabularis_lib::runtime::RuntimeContext;

struct NoSecrets;
impl tabularis_lib::runtime::secrets::RuntimeSecrets for NoSecrets {
    fn get(&self, _a: &str) -> Result<Option<String>, String> { Ok(None) }
    fn set(&self, _a: &str, _v: &str) -> Result<(), String> { Ok(()) }
    fn delete(&self, _a: &str) -> Result<(), String> { Ok(()) }
}

fn runtime(dir: &Path, params: &ConnectionParams) -> RuntimeContext {
    let runtime = RuntimeContext::new(
        Arc::new(FixedRuntimePaths::new(dir.to_path_buf(), dir.to_path_buf())),
        Arc::new(NoopRuntimeEvents),
        Arc::new(NoSecrets),
    );
    let connection = SavedConnection {
        managed_by: None, id: "mysql".into(), name: "mysql".into(), params: params.clone(),
        plugin_secret_keys: Vec::new(), group_id: None, sort_order: None,
        detect_json_in_text_columns: None, appearance: None, tag_ids: None,
        environment: None, managed: false,
    };
    tabularis_lib::persistence::save_connections_file(
        &runtime.paths.connections_file(),
        &ConnectionsFile { connections: vec![connection], ..Default::default() },
    ).expect("save connection");
    runtime
}

#[tokio::test]
#[ignore]
async fn probe() {
    let file = std::env::var("PROBE_FILE").unwrap();
    let target = std::env::var("PROBE_DB").unwrap();
    let params = ConnectionParams {
        driver: "mysql".into(), host: Some("127.0.0.1".into()), port: Some(33060),
        username: Some("root".into()), password: Some("password".into()),
        database: DatabaseSelection::Single(target.clone()),
        ssl_mode: Some("required".into()),
        pipes_as_concat: std::env::var("PROBE_NO_PIPES").ok().map(|_| false),
        ..Default::default()
    };
    tabularis_lib::drivers::registry::register_driver(mysql::MysqlDriver::new()).await;
    let temp = tempfile::tempdir().unwrap();
    let runtime = runtime(temp.path(), &params);
    let state = Arc::new(DumpCancellationState::default());
    let task = {
        let (runtime, state, target) = (runtime.clone(), state.clone(), target.clone());
        tokio::spawn(async move {
            import_database(&runtime, &state, None, "mysql".into(),
                ImportSource::ServerPath(file.into()), None, Some(target), false).await
        })
    };
    if let Ok(ms) = std::env::var("PROBE_CANCEL_MS") {
        tokio::time::sleep(Duration::from_millis(ms.parse().unwrap())).await;
        println!("PROBE_CANCEL: {:?}", cancel_job(&state, None, JobKind::Import, "mysql"));
        println!("PROBE_RESULT: {:?}", task.await.unwrap());
        let options = MySqlConnectOptions::new().host("127.0.0.1").port(33060)
            .username("root").password("password").ssl_mode(MySqlSslMode::Required);
        let mut c = MySqlConnection::connect_with(&options).await.unwrap();
        c.execute(sqlx::raw_sql("SET lock_wait_timeout = 60")).await.unwrap();
        let started = Instant::now();
        let row = c.fetch_one(sqlx::raw_sql(&format!("SELECT COUNT(*) FROM {target}.t"))).await;
        println!("PROBE_READ: {:?} after {:?}", row.map(|r| r.get::<i64, _>(0)), started.elapsed());
    } else {
        println!("PROBE_RESULT: {:?}", task.await.unwrap());
    }
}
