use std::sync::Arc;

use desktop_runtime::{Result, RuntimeHandle};
use grail_db_execute::TransactionStatement;
use serde_json::{Value, json};

use super::failure;

pub async fn complete_onboarding(runtime: &RuntimeHandle) -> Result<()> {
    runtime
        .submit(|services| async move {
            services
                .executor
                .execute_transaction(vec![setting(
                    crate::product::onboarding::NEEDED_KEY,
                    Value::Bool(false),
                )])
                .await
                .map_err(failure)?;
            Ok(())
        })?
        .receive()
        .await
}

pub fn statement(sql: &str, params: Vec<Value>) -> TransactionStatement {
    TransactionStatement {
        sql: sql.into(),
        params,
        expected_rows_affected: Some(1),
    }
}

pub fn setting(key: &str, value: Value) -> TransactionStatement {
    statement(
        "INSERT INTO app_settings (id,value_json) VALUES (?,?) ON CONFLICT(id) DO UPDATE SET value_json=excluded.value_json,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
        vec![json!(key), json!(value.to_string())],
    )
}

pub async fn setting_value(runtime: &RuntimeHandle, key: Arc<str>) -> Result<Option<Value>> {
    runtime
        .submit(move |services| async move {
            let rows = services
                .executor
                .execute(
                    "SELECT value_json FROM app_settings WHERE id=?".into(),
                    vec![json!(key)],
                )
                .await
                .map_err(failure)?;
            rows.first()
                .map(|row| {
                    serde_json::from_str(row["value_json"].as_str().unwrap_or("null"))
                        .map_err(failure)
                })
                .transpose()
        })?
        .receive()
        .await
}
