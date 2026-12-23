use std::sync::Arc;

use desktop_runtime::{Result, RuntimeHandle, SessionId};
use grail_db_execute::TransactionStatement;
use serde_json::{Value, json};
use uuid::Uuid;

use super::failure;

const WELCOME: &str = "Welcome to Grail 👋\n\nThis note is a quick way to see how Grail works.\n\nClick **Join & record** in the top-right corner. It will open a private, prerecorded demo meeting, so you don't have to worry about your camera or microphone. Grail will save the audio. To create a transcript and notes, choose a provider in **Settings → Voice**; if one is not ready, Grail will show you a setup shortcut.\n\nWhen the video ends, Grail will stop listening. If transcription and intelligence are configured, it will start creating your summary automatically.";

pub async fn complete_onboarding(runtime: &RuntimeHandle) -> Result<SessionId> {
    runtime.submit(|services| async move {
        let existing = services.executor.execute(
            "SELECT id FROM sessions WHERE deleted_at IS NULL AND CASE WHEN json_valid(event_json) THEN json_extract(event_json, '$.tracking_id') END = ? ORDER BY created_at, id LIMIT 1".into(),
            vec![json!(crate::product::onboarding::demo::TRACKING_ID)],
        ).await.map_err(failure)?;
        let id = existing.first().and_then(|row| row["id"].as_str())
            .map(str::to_owned).unwrap_or_else(|| Uuid::new_v4().to_string());
        let mut statements = Vec::new();
        if existing.is_empty() {
            let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            statements.push(statement(
                "INSERT INTO sessions (id,title,kind,event_json) VALUES (?,'Welcome to Grail','meeting',?)",
                vec![json!(id), json!(json!({
                    "tracking_id": crate::product::onboarding::demo::TRACKING_ID, "calendar_id": "", "title": "Welcome to Grail",
                    "started_at": now, "ended_at": "", "is_all_day": false,
                    "has_recurrence_rules": false, "meeting_link": crate::product::onboarding::demo::URL,
                    "description": "A private, prerecorded introduction to Grail."
                }).to_string())],
            ));
            statements.push(statement(
                "INSERT INTO session_documents (id,session_id,body) VALUES (?,?,?)",
                vec![json!(id), json!(id), json!(grail_tiptap::md_to_tiptap_json(WELCOME).map_err(failure)?.to_string())],
            ));
        }
        statements.push(setting(crate::product::onboarding::NEEDED_KEY, Value::Bool(false)));
        services.executor.execute_transaction(statements).await.map_err(failure)?;
        Ok(id.into())
    })?.receive().await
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
