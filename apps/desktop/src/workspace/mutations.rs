use desktop_runtime::{Result, ServiceError};
use grail_db_execute::{DbExecutor, TransactionStatement};
use serde_json::Value;

pub(super) const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ','now')";

pub(super) fn failure(error: impl std::fmt::Display) -> ServiceError {
    ServiceError::Failed(error.to_string().into())
}

pub(super) fn statement(
    sql: String,
    params: Vec<Value>,
    expected: Option<u64>,
) -> TransactionStatement {
    TransactionStatement {
        sql,
        params,
        expected_rows_affected: expected,
    }
}

pub(super) async fn transaction(
    executor: &DbExecutor,
    statements: Vec<TransactionStatement>,
) -> Result<()> {
    executor
        .execute_transaction(statements)
        .await
        .map(|_| ())
        .map_err(|error| match error {
            grail_db_execute::Error::UnexpectedRowsAffected { .. } => ServiceError::Conflict,
            error => failure(error),
        })
}

pub fn decode_json_text(text: &str) -> Result<Value> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| ServiceError::Failed(format!("Invalid stored JSON: {error}").into()))?;
    if let Value::String(nested) = value {
        serde_json::from_str(&nested).map_err(|error| {
            ServiceError::Failed(format!("Invalid nested stored JSON: {error}").into())
        })
    } else {
        Ok(value)
    }
}
