use tabularis_lib::application::output::OutputTable;
use tabularis_lib::drivers::driver_trait::DatabaseDriver;
use tabularis_lib::models::{ConnectionParams, DatabaseSelection};
use tabularis_lib::transport::cli::{print_table, OutputFormat};

async fn show<D: DatabaseDriver>(driver: D, params: &ConnectionParams, setup: &[&str]) {
    for sql in setup {
        driver.execute_query(params, sql, None, 1, None).await.unwrap();
    }
    for query in ["SELECT id, total FROM probe_orders WHERE id = 0", "SELECT id, total FROM probe_orders"] {
        for limit in [None, Some(100)] {
            let result = driver.execute_query(params, query, limit, 1, None).await.unwrap();
            println!("PROBE {} {query:?} limit {limit:?}: columns {:?} rows {}", params.driver, result.columns, result.rows.len());
            let table = OutputTable::from_query_result(result, limit.map(u64::from));
            for format in [OutputFormat::Csv, OutputFormat::Json] {
                println!("PROBE {format:?} >>>");
                let _ = print_table(&table, format);
                println!("<<<");
            }
        }
    }
}

const SETUP: [&str; 3] = [
    "DROP TABLE IF EXISTS probe_orders",
    "CREATE TABLE probe_orders (id INTEGER PRIMARY KEY, total INTEGER)",
    "INSERT INTO probe_orders VALUES (1, 10)",
];

#[tokio::test]
async fn probe_empty_result() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("probe.sqlite");
    std::fs::File::create(&path).unwrap();
    let sqlite = ConnectionParams {
        driver: "sqlite".to_string(),
        database: DatabaseSelection::Single(path.to_string_lossy().into_owned()),
        ..Default::default()
    };
    show(tabularis_lib::drivers::sqlite::SqliteDriver::new(), &sqlite, &SETUP).await;
    let mysql = ConnectionParams {
        driver: "mysql".to_string(),
        host: Some("127.0.0.1".to_string()),
        port: Some(33060),
        username: Some("root".to_string()),
        password: Some("password".to_string()),
        database: DatabaseSelection::Single("testdb".to_string()),
        ..Default::default()
    };
    show(tabularis_lib::drivers::mysql::MysqlDriver::new(), &mysql, &SETUP).await;
}
