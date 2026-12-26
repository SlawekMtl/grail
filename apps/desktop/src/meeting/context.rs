use desktop_runtime::{
    CancellationToken, DocumentId, DocumentSnapshot, Result, RuntimeHandle, ServiceError, SessionId,
};
use grail_template_app::{
    EnhanceSystem, EnhanceTemplate, EnhanceUser, Participant, Segment, Session, TemplateSection,
    Transcript,
};
use serde_json::{Value, json};

use super::{
    ai::SummaryContext,
    config::preferences,
    model::{MAX_TEXT, failure},
    store::{TranscriptStore, statement, string},
};

pub async fn load_summary(
    runtime: &RuntimeHandle,
    session: SessionId,
    target: Option<DocumentId>,
    template: Option<Option<String>>,
    if_empty: bool,
) -> Result<Option<(DocumentSnapshot, SummaryContext)>> {
    prepare_summary(
        runtime,
        session,
        SummaryRequest {
            target,
            template,
            if_empty,
            if_unwritten: false,
        },
    )
    .await
}

pub async fn load_unwritten_summary(
    runtime: &RuntimeHandle,
    session: SessionId,
    target: DocumentId,
) -> Result<Option<(DocumentSnapshot, SummaryContext)>> {
    prepare_summary(
        runtime,
        session,
        SummaryRequest {
            target: Some(target),
            template: None,
            if_empty: false,
            if_unwritten: true,
        },
    )
    .await
}

async fn prepare_summary(
    runtime: &RuntimeHandle,
    session: SessionId,
    request: SummaryRequest,
) -> Result<Option<(DocumentSnapshot, SummaryContext)>> {
    let settings = preferences(runtime).await?;
    let template_id = settings.text("selected_template_id");
    let Some(content) = snapshot(runtime, session.clone(), template_id, request).await? else {
        return Ok(None);
    };
    let base = content.summary.ok_or(ServiceError::Conflict)?;
    let transcripts = TranscriptStore(runtime.clone())
        .load(session.clone(), CancellationToken::new())?
        .receive()
        .await?;
    let transcript = Transcript {
        started_at: transcripts
            .transcripts
            .iter()
            .filter_map(|t| u64::try_from(t.started_at).ok())
            .min(),
        ended_at: None,
        segments: transcripts
            .segments
            .iter()
            .map(|segment| Segment {
                speaker: segment.speaker_label.clone(),
                text: segment.text.clone(),
                start_ms: Some(segment.start_ms),
            })
            .collect(),
        now_ms: None,
    };
    let language = Some(settings.text("ai_language")).filter(|s| !s.is_empty());
    let mut dictionary_terms = settings
        .strings("personalization_dictionary_terms")
        .unwrap_or_default();
    super::config::normalize_keywords(&mut dictionary_terms);
    let summary = SummaryContext {
        system: EnhanceSystem {
            language,
            format_override: if content.template.is_none() {
                settings.text("auto_summary_prompt")
            } else {
                String::new()
            },
            dictionary_terms,
            brief: false,
        },
        user: EnhanceUser {
            session: content.session,
            participants: content.participants,
            template: content.template,
            transcripts: vec![transcript],
            pre_meeting_memo: content.pre_memo,
            post_meeting_memo: content.memo,
        },
    };
    Ok(Some((base, summary)))
}

struct SummaryRequest {
    target: Option<DocumentId>,
    template: Option<Option<String>>,
    if_empty: bool,
    if_unwritten: bool,
}

fn template_candidates<'a>(summary: &'a str, memo: &'a str, default: &'a str) -> Vec<&'a str> {
    let mut candidates = Vec::with_capacity(3);
    for candidate in [summary, memo, default] {
        if !candidate.is_empty() && !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    candidates
}

#[cfg(test)]
fn summary_template(
    explicit: Option<Option<String>>,
    summary: &str,
    memo: &str,
    default: &str,
) -> String {
    match explicit {
        Some(choice) => choice.unwrap_or_default(),
        None => template_candidates(summary, memo, default)
            .into_iter()
            .next()
            .unwrap_or_default()
            .to_owned(),
    }
}

fn decode_enhance_template(row: &Value) -> Result<EnhanceTemplate> {
    let sections = crate::workspace::templates::decode_sections(string(row, "sections_json")?)
        .map_err(failure)?
        .into_iter()
        .map(|section| TemplateSection {
            title: section.title.to_string(),
            description: (!section.description.is_empty()).then(|| section.description.to_string()),
        })
        .collect();
    Ok(EnhanceTemplate {
        title: string(row, "title")?.into(),
        description: row["description"].as_str().map(str::to_owned),
        sections,
    })
}

async fn resolve_template(
    executor: &grail_db_execute::DbExecutor,
    explicit: Option<Option<String>>,
    summary: &str,
    memo: &str,
    default: &str,
) -> Result<(String, Option<EnhanceTemplate>)> {
    let lookup = |id: String| async move {
        let row = executor
            .execute(
                "SELECT title, description, sections_json FROM templates WHERE id = ?".into(),
                vec![json!(id)],
            )
            .await
            .map_err(failure)?
            .into_iter()
            .next();
        Ok::<_, ServiceError>(row)
    };
    if let Some(choice) = explicit {
        let id = choice.unwrap_or_default();
        if id.is_empty() {
            return Ok((String::new(), None));
        }
        return match lookup(id.clone()).await? {
            Some(row) => Ok((id, Some(decode_enhance_template(&row)?))),
            None => Ok((String::new(), None)),
        };
    }
    for candidate in template_candidates(summary, memo, default) {
        if let Some(row) = lookup(candidate.to_owned()).await? {
            match decode_enhance_template(&row) {
                Ok(template) => return Ok((candidate.to_owned(), Some(template))),
                Err(error) => {
                    tracing::warn!(
                        template_id = candidate,
                        %error,
                        "skipping unusable implicit summary template candidate"
                    );
                }
            }
        }
    }
    Ok((String::new(), None))
}

struct Snapshot {
    session: Session,
    memo: String,
    pre_memo: String,
    participants: Vec<Participant>,
    template: Option<EnhanceTemplate>,
    summary: Option<DocumentSnapshot>,
}

async fn snapshot(
    runtime: &RuntimeHandle,
    session: SessionId,
    default_template: String,
    request: SummaryRequest,
) -> Result<Option<Snapshot>> {
    runtime.submit(move |services| async move {
        let rows = services.executor.execute("SELECT s.title, s.created_at, s.event_json FROM sessions s WHERE s.id = ? AND s.deleted_at IS NULL AND (s.locked = 0 OR s.id IN (SELECT value FROM json_each(?)))".into(), vec![json!(session), super::access::param()]).await.map_err(failure)?;
        let row = rows.first().ok_or(ServiceError::Conflict)?;
        let title = string(row, "title")?.to_owned();
        let event: Value = serde_json::from_str(string(row, "event_json")?).unwrap_or(Value::Null);
        let event_name = event["title"].as_str().or_else(|| event["name"].as_str()).map(str::to_owned);
        let docs = services.executor.execute("SELECT id, session_id, body_format, body, updated_at, kind, template_id FROM session_documents WHERE session_id = ? AND deleted_at IS NULL AND kind NOT IN ('meeting_chat', 'meeting_screen') ORDER BY sort_order, created_at, id LIMIT 101".into(), vec![json!(session)]).await.map_err(failure)?;
        if docs.len() > 100 { return Err(failure("Meeting contains too many documents for AI context.")); }
        let is_summary = |document: &Value| document["kind"] == "summary" || document["kind"] == "template_output";
        let SummaryRequest {
            target,
            template,
            if_empty,
            if_unwritten,
        } = request;
        let explicit = (!if_unwritten).then_some(template);
        let chosen = match &target {
            Some(id) => Some(docs.iter().find(|document| document["id"] == json!(id) && is_summary(document)).ok_or(ServiceError::Conflict)?),
            None => docs.iter().find(|document| is_summary(document)),
        };
        if if_empty {
            for document in docs.iter().filter(|document| {
                is_summary(document)
                    && target
                        .as_ref()
                        .is_none_or(|id| document["id"] == json!(id))
            }) {
                if crate::workspace::summary_has_content(string(document, "body")?, &title) {
                    return Ok(None);
                }
            }
        }
        if if_unwritten
            && let Some(document) = chosen
            && !crate::workspace::summary_unwritten(
                string(document, "body_format")?,
                string(document, "body")?,
            )
        {
            return Ok(None);
        }
        let memo_template = docs.iter().find(|document| document["kind"] == "note").and_then(|document| document["template_id"].as_str()).unwrap_or_default();
        let chosen_template = chosen.and_then(|document| document["template_id"].as_str()).unwrap_or_default();
        let (template_id, template) = match &explicit {
            Some(explicit) => {
                resolve_template(
                    &services.executor,
                    explicit.clone(),
                    chosen_template,
                    memo_template,
                    &default_template,
                )
                .await?
            }
            None => match chosen {
                Some(_) => {
                    resolve_template(
                        &services.executor,
                        Some((!chosen_template.is_empty()).then(|| chosen_template.to_owned())),
                        "",
                        "",
                        "",
                    )
                    .await?
                }
                None => {
                    resolve_template(
                        &services.executor,
                        None,
                        "",
                        "",
                        &default_template,
                    )
                    .await?
                }
            },
        };
        let summary_title = template
            .as_ref()
            .map(|template| template.title.trim())
            .filter(|title| !title.is_empty())
            .unwrap_or("Summary")
            .to_owned();
        let kind = if template_id.is_empty() { "summary" } else { "template_output" };
        let mut memo = String::new();
        for document in &docs {
            if string(document, "body")?.len() > MAX_TEXT { return Err(failure("Meeting document exceeds context limit.")); }
            if document["kind"] == "note" { memo = markdown(string(document, "body")?, string(document, "body_format")?)?; }
        }
        let summary = match (chosen, explicit.is_some()) {
            (Some(document), true) if document["template_id"] != json!(template_id) || document["kind"] != kind => {
                let id = string(document, "id")?.to_owned();
                services.executor.execute_transaction(vec![statement(
                    "UPDATE session_documents SET kind = ?, template_id = ?, title = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ? AND session_id = ? AND kind IN ('summary', 'template_output') AND deleted_at IS NULL",
                    vec![json!(kind), json!(template_id), json!(summary_title), json!(id), json!(session)], Some(1)),
                ]).await.map_err(failure)?;
                let rows = services.executor.execute("SELECT id, session_id, body_format, body, updated_at FROM session_documents WHERE id = ?".into(), vec![json!(id)]).await.map_err(failure)?;
                Some(document_snapshot(
                    rows.first().ok_or(ServiceError::Conflict)?,
                    &services,
                )?)
            }
            (Some(document), _) => Some(document_snapshot(document, &services)?),
            (None, true) => {
                let id = uuid::Uuid::new_v4().to_string();
                let body = json!({"type": "doc", "content": []}).to_string();
                services.executor.execute_transaction(vec![statement(
                    "INSERT INTO session_documents (id, session_id, workspace_id, kind, template_id, title, body_format, body) SELECT ?, id, workspace_id, ?, ?, ?, 'prosemirror_json', ? FROM sessions WHERE id = ? AND deleted_at IS NULL AND (locked = 0 OR id IN (SELECT value FROM json_each(?)))",
                    vec![json!(id), json!(kind), json!(template_id), json!(summary_title), json!(body), json!(session), super::access::param()], Some(1)),
                ]).await.map_err(failure)?;
                let rows = services.executor.execute("SELECT id, session_id, body_format, body, updated_at FROM session_documents WHERE id = ?".into(), vec![json!(id)]).await.map_err(failure)?;
                Some(document_snapshot(
                    rows.first().ok_or(ServiceError::Conflict)?,
                    &services,
                )?)
            }
            (None, false) => None,
        };
        let participants = services.executor.execute("SELECT COALESCE(NULLIF(h.name, ''), p.display_name) AS name, h.job_title, o.name AS organization FROM session_participants p LEFT JOIN humans h ON h.id = p.human_id AND h.deleted_at IS NULL LEFT JOIN organizations o ON o.id = h.organization_id AND o.deleted_at IS NULL WHERE p.session_id = ? AND p.source <> 'excluded' AND p.deleted_at IS NULL ORDER BY p.id LIMIT 500".into(), vec![json!(session)]).await.map_err(failure)?
            .into_iter().map(|row| {
                let text = |key: &str| row[key].as_str().map(str::trim).filter(|value| !value.is_empty()).map(str::to_owned);
                Participant { name: row["name"].as_str().unwrap_or_default().into(), job_title: text("job_title"), organization: text("organization") }
            }).collect();
        let rows = services.executor.execute("SELECT memo FROM transcripts WHERE session_id = ? AND deleted_at IS NULL ORDER BY started_at_ms, id LIMIT 1".into(), vec![json!(session)]).await.map_err(failure)?;
        let pre_memo = transcript_memo(rows.first().and_then(|row| row["memo"].as_str()).unwrap_or_default());
        Ok(Some(Snapshot {
            session: Session { title: Some(title), started_at: Some(string(row, "created_at")?.into()), ended_at: None, event: event_name.map(|name| grail_template_app::Event { name }) },
            memo, pre_memo, participants, template, summary,
        }))
    })?.receive().await
}

pub fn markdown(body: &str, format: &str) -> Result<String> {
    if body.is_empty() {
        return Ok(String::new());
    }
    match format {
        "markdown" | "text" => Ok(body.into()),
        "prosemirror_json" => {
            grail_tiptap::tiptap_json_to_md(&serde_json::from_str(body).map_err(failure)?)
                .map_err(failure)
        }
        _ => Err(failure("Document format cannot be used as AI context.")),
    }
}

fn transcript_memo(memo: &str) -> String {
    let trimmed = memo.trim_start();
    if trimmed.starts_with('{')
        && let Ok(doc) = serde_json::from_str::<Value>(trimmed)
        && doc["type"] == "doc"
        && let Ok(md) = grail_tiptap::tiptap_json_to_md(&doc)
    {
        return md;
    }
    memo.to_owned()
}

pub(super) fn document_snapshot(
    row: &Value,
    services: &desktop_runtime::Services,
) -> Result<DocumentSnapshot> {
    let id: DocumentId = string(row, "id")?.to_owned().into();
    let session_id: SessionId = string(row, "session_id")?.to_owned().into();
    let observed_seq = Some(services.observe_document(&id, &session_id));
    Ok(DocumentSnapshot {
        id,
        session_id,
        body_format: string(row, "body_format")?.into(),
        body: string(row, "body")?.into(),
        updated_at: string(row, "updated_at")?.into(),
        observed_seq,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_template_follows_shipping_enhancer_order() {
        let pick = |explicit, summary, memo| summary_template(explicit, summary, memo, "default");
        assert_eq!(pick(Some(None), "summary", "memo"), "");
        assert_eq!(
            pick(Some(Some("chosen".into())), "summary", "memo"),
            "chosen"
        );
        assert_eq!(pick(None, "summary", "memo"), "summary");
        assert_eq!(pick(None, "", "memo"), "memo");
        assert_eq!(pick(None, "", ""), "default");
    }

    #[tokio::test]
    async fn load_summary_uses_default_respects_explicit_override_and_falls_back_when_deleted() {
        let root = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(desktop_runtime::Profile {
            database: root.path().join("summary-template.sqlite"),
        })
        .unwrap();
        ready.receive().await.unwrap();
        let sql = |query: &'static str, params: Vec<Value>| {
            let runtime = runtime.clone();
            async move {
                runtime
                    .submit(move |services| async move {
                        services
                            .executor
                            .execute(query.into(), params)
                            .await
                            .map_err(failure)
                    })
                    .unwrap()
                    .receive()
                    .await
                    .unwrap()
            }
        };
        let legacy_sections =
            json!(json!([{"title": "Agenda", "description": "Topics"}]).to_string()).to_string();
        sql(
            "INSERT INTO templates (id,title,description,sections_json) VALUES
             ('tpl-global','Global','Default','[{\"title\":\"Global Section\"}]'),
             ('tpl-oneoff','One-Off','Ad hoc','[{\"title\":\"Ad Hoc\"}]'),
             ('tpl-legacy','Legacy','',?),
             ('tpl-corrupt','Broken','','not-valid-json')",
            vec![json!(legacy_sections)],
        )
        .await;
        sql(
            "INSERT INTO app_settings (id,value_json) VALUES ('selected_template_id','\"tpl-global\"')",
            vec![],
        )
        .await;
        sql(
            "INSERT INTO sessions (id,title,event_json) VALUES
             ('s-plain','Ad Hoc','{}'),
             ('s-legacy','Legacy Weekly','{}'),
             ('s-corrupt','Broken Weekly','{}'),
             ('s-auto','Weekly 4','{}')",
            vec![],
        )
        .await;
        sql(
            "INSERT INTO session_documents (id,session_id,kind,template_id,title,body_format,body) VALUES
             ('n-legacy','s-legacy','note','tpl-legacy','Memo','prosemirror_json',''),
             ('n-corrupt','s-corrupt','note','tpl-corrupt','Memo','prosemirror_json','')",
            vec![],
        )
        .await;

        let (doc, plain_ctx) =
            load_summary(&runtime, SessionId("s-plain".into()), None, None, false)
                .await
                .unwrap()
                .expect("plain summary context");
        assert_eq!(
            plain_ctx
                .user
                .template
                .as_ref()
                .map(|template| template.title.as_str()),
            Some("Global")
        );
        let row = &sql(
            "SELECT kind, template_id, title FROM session_documents WHERE id = ?",
            vec![json!(doc.id.0)],
        )
        .await[0];
        assert_eq!(row["kind"], "template_output");
        assert_eq!(row["template_id"], "tpl-global");
        assert_eq!(row["title"], "Global");

        let (doc, oneoff_ctx) = load_summary(
            &runtime,
            SessionId("s-plain".into()),
            Some(doc.id.clone()),
            Some(Some("tpl-oneoff".into())),
            false,
        )
        .await
        .unwrap()
        .expect("explicit override summary context");
        assert_eq!(
            oneoff_ctx
                .user
                .template
                .as_ref()
                .map(|template| template.title.as_str()),
            Some("One-Off")
        );

        let (_, auto_ctx) = load_summary(
            &runtime,
            SessionId("s-plain".into()),
            Some(doc.id.clone()),
            Some(None),
            false,
        )
        .await
        .unwrap()
        .expect("explicit auto summary context");
        assert!(auto_ctx.user.template.is_none());

        let (_, legacy_ctx) =
            load_summary(&runtime, SessionId("s-legacy".into()), None, None, false)
                .await
                .unwrap()
                .expect("legacy memo template context");
        let legacy_tpl = legacy_ctx.user.template.expect("legacy template");
        assert_eq!(legacy_tpl.title, "Legacy");
        assert_eq!(legacy_tpl.sections.len(), 1);
        assert_eq!(legacy_tpl.sections[0].title, "Agenda");
        assert_eq!(
            legacy_tpl.sections[0].description.as_deref(),
            Some("Topics")
        );

        let (_, corrupt_fallback_ctx) =
            load_summary(&runtime, SessionId("s-corrupt".into()), None, None, false)
                .await
                .unwrap()
                .expect("corrupt implicit template falls back to global default");
        assert_eq!(
            corrupt_fallback_ctx
                .user
                .template
                .as_ref()
                .map(|template| template.title.as_str()),
            Some("Global")
        );

        sql("DELETE FROM templates WHERE id = 'tpl-global'", vec![]).await;
        let (auto_doc, fallback_auto_ctx) =
            load_summary(&runtime, SessionId("s-auto".into()), None, None, false)
                .await
                .unwrap()
                .expect("fallback auto summary context");
        assert!(fallback_auto_ctx.user.template.is_none());
        let auto_row = &sql(
            "SELECT kind, template_id, title FROM session_documents WHERE id = ?",
            vec![json!(auto_doc.id.0)],
        )
        .await[0];
        assert_eq!(auto_row["kind"], "summary");
        assert_eq!(auto_row["template_id"], "");
        assert_eq!(auto_row["title"], "Summary");

        runtime.shutdown().await.unwrap();
    }

    #[test]
    fn transcript_memo_converts_legacy_prosemirror_json() {
        let legacy = r#"{"type":"doc","content":[{"type":"heading","attrs":{"level":1},"content":[{"type":"text","text":"Prep"}]},{"type":"paragraph","content":[{"type":"text","text":"Ask about scope"}]}]}"#;
        let md = transcript_memo(legacy);
        assert!(md.contains("# Prep"));
        assert!(md.contains("Ask about scope"));
        assert!(!md.contains("\"type\""));
        assert_eq!(
            transcript_memo("# Prep\n\n- Ask about scope"),
            "# Prep\n\n- Ask about scope"
        );
        assert_eq!(transcript_memo("{not json"), "{not json");
        assert_eq!(
            transcript_memo(r#"{"type":"other"}"#),
            r#"{"type":"other"}"#
        );
        assert_eq!(transcript_memo(""), "");
    }
}
