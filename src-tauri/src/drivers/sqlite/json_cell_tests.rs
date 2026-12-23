use super::{insert_record, update_record};
use crate::models::{ConnectionParams, DatabaseSelection};
use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::collections::HashMap;

async fn setup() -> (ConnectionParams, tempfile::NamedTempFile) {
    let file = tempfile::NamedTempFile::new().unwrap();
    let path = file.path().to_str().unwrap().to_string();
    let pool = SqlitePoolOptions::new()
        .connect_with(SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    sqlx::query("CREATE TABLE docs (id INTEGER PRIMARY KEY, body JSON)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO docs VALUES (1, '{\"a\":1}')")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let params = ConnectionParams {
        driver: "sqlite".to_string(),
        database: DatabaseSelection::Single(path),
        ..Default::default()
    };
    (params, file)
}

async fn update(value: Value) -> Result<u64, String> {
    let (params, _file) = setup().await;
    let pk = HashMap::from([("id".to_string(), json!(1))]);
    update_record(&params, "docs", &pk, "body", value, 1024).await
}

#[tokio::test]
async fn hunt_control_json_as_text_is_saved() {
    assert_eq!(update(json!("{\"a\":2}")).await, Ok(1));
}

#[tokio::test]
async fn hunt_json_object_is_saved() {
    assert_eq!(update(json!({"a": 2})).await, Ok(1));
}

#[tokio::test]
async fn hunt_json_array_is_saved() {
    assert_eq!(update(json!([1, 2])).await, Ok(1));
}

#[tokio::test]
async fn hunt_json_object_is_inserted() {
    let (params, _file) = setup().await;
    let data = HashMap::from([("body".to_string(), json!({"a": 2}))]);
    assert_eq!(insert_record(&params, "docs", data, 1024).await, Ok(1));
}
