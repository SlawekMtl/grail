use std::sync::Arc;

use desktop_runtime::{
    CancellationToken, DocumentSnapshot, Result, RuntimeHandle, SaveDocument, ServiceError,
    SessionId,
};
use futures::{StreamExt, future::BoxFuture, stream::BoxStream};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use super::model::{MAX_TEXT, failure};

mod condense;

const WELCOME_TRACKING_ID: &str = "grail-onboarding-demo-v1";

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Part {
    Text {
        text: String,
    },
    Reasoning {
        text: String,
    },
    #[serde(rename = "dynamic-tool")]
    Tool {
        #[serde(rename = "toolCallId")]
        call_id: String,
        #[serde(rename = "toolName")]
        name: String,
        state: String,
        input: Value,
        output: Value,
        #[serde(rename = "errorText", default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub role: Role,
    pub parts: Vec<Part>,
}

#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    System,
}

pub enum ProviderEvent {
    Text(String),
    Reasoning(String),
    Tool {
        call_id: String,
        name: String,
        input: Value,
    },
}

pub struct Request {
    pub session: SessionId,
    pub messages: Vec<Message>,
    pub tools_allowed: bool,
    pub structured: Option<Structured>,
    pub cancellation: CancellationToken,
}

#[derive(Clone)]
pub struct Structured {
    pub schema: Value,
    pub max_tokens: u32,
}

pub trait ProviderAdapter: Send + Sync {
    fn stream(
        &self,
        request: Request,
    ) -> BoxFuture<'static, Result<BoxStream<'static, Result<ProviderEvent>>>>;

    fn context_window(&self) -> Option<usize> {
        None
    }
}

pub type ProviderResolver =
    Arc<dyn Fn(SessionId) -> BoxFuture<'static, Result<Arc<dyn ProviderAdapter>>> + Send + Sync>;
pub type StreamObserver = Arc<dyn Fn(StreamUpdate) + Send + Sync>;
type Job = BoxFuture<'static, ()>;
pub type CaptureActivity = Arc<dyn Fn(&SessionId) -> bool + Send + Sync>;

pub struct StreamUpdate {
    pub task: u64,
    pub text: String,
    pub reasoning: String,
    pub tools: Vec<Part>,
}

pub struct AiServices {
    pub runtime: RuntimeHandle,
    pub resolve: ProviderResolver,
    pub capture_active: CaptureActivity,
    jobs: mpsc::Sender<Job>,
}

impl AiServices {
    pub async fn flush(&self) -> Result<()> {
        let (send, receive) = oneshot::channel();
        self.jobs
            .send(Box::pin(async move {
                let _ = send.send(());
            }))
            .await
            .map_err(|_| ServiceError::Closed)?;
        receive.await.map_err(|_| ServiceError::Closed)
    }

    pub fn enqueue<T: Send + 'static>(
        &self,
        operation: BoxFuture<'static, Result<T>>,
    ) -> Result<oneshot::Receiver<Result<T>>> {
        let (send, receive) = oneshot::channel();
        self.jobs
            .try_send(Box::pin(async move {
                let _ = send.send(operation.await);
            }))
            .map_err(|_| ServiceError::Busy)?;
        Ok(receive)
    }

    pub fn new(
        runtime: RuntimeHandle,
        resolve: ProviderResolver,
        capture_active: CaptureActivity,
    ) -> Result<Self> {
        let (jobs, mut queue) = mpsc::channel::<Job>(8);
        let executor = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(failure)?;
        std::thread::Builder::new()
            .name("meeting-ai".into())
            .spawn(move || {
                executor.block_on(async move {
                    while let Some(job) = queue.recv().await {
                        job.await;
                    }
                })
            })
            .map_err(failure)?;
        Ok(Self {
            runtime,
            resolve,
            capture_active,
            jobs,
        })
    }

    pub fn queue_summary(
        self: &Arc<Self>,
        base: DocumentSnapshot,
        context: SummaryContext,
        cancellation: CancellationToken,
        observe: StreamObserver,
    ) -> Result<oneshot::Receiver<Result<DocumentSnapshot>>> {
        let services = self.clone();
        let (send, receive) = oneshot::channel();
        self.jobs
            .try_send(Box::pin(async move {
                let _ = send.send(
                    services
                        .summarize(base, context, cancellation, observe)
                        .await,
                );
            }))
            .map_err(|_| ServiceError::Busy)?;
        Ok(receive)
    }

    pub async fn summarize(
        &self,
        base: DocumentSnapshot,
        context: SummaryContext,
        cancellation: CancellationToken,
        observe: StreamObserver,
    ) -> Result<DocumentSnapshot> {
        self.summarize_with_provider(base, context, cancellation, observe)
            .await
            .map(|(saved, _)| saved)
    }

    pub async fn summarize_with_provider(
        &self,
        base: DocumentSnapshot,
        context: SummaryContext,
        cancellation: CancellationToken,
        observe: StreamObserver,
    ) -> Result<(DocumentSnapshot, Arc<dyn ProviderAdapter>)> {
        if (self.capture_active)(&base.session_id) {
            return Err(ServiceError::Busy);
        }
        let target = base.id.clone();
        let session = base.session_id.clone();
        self.runtime.read(cancellation.clone(), move |services| async move {
            let rows = services.executor.execute("SELECT id FROM session_documents WHERE id = ? AND session_id = ? AND kind IN ('summary', 'template_output') AND deleted_at IS NULL".into(), vec![json!(target), json!(session)]).await.map_err(failure)?;
            if rows.is_empty() { return Err(ServiceError::Conflict); }
            Ok(())
        })?.receive().await?;
        let system =
            grail_template_app::render(grail_template_app::Template::EnhanceSystem(context.system))
                .map_err(failure)?;
        let mut user = grail_template_app::render(grail_template_app::Template::EnhanceUser(
            Box::new(context.user.clone()),
        ))
        .map_err(failure)?;
        if system.len() + user.len() > MAX_TEXT {
            return Err(failure(
                "Summary context exceeds the bounded provider input.",
            ));
        }
        let provider = tokio::select! {
            _ = cancellation.cancelled() => return Err(ServiceError::Cancelled),
            result = (self.resolve)(base.session_id.clone()) => result?,
        };
        if let Some(window) = provider.context_window()
            && !condense::fits(&system, &user, window)
        {
            user = condense::fit(
                provider.as_ref(),
                &system,
                context.user,
                window,
                &base.session_id,
                &cancellation,
            )
            .await?;
        }
        let request = Request {
            session: base.session_id.clone(),
            messages: vec![
                Message {
                    id: "system".into(),
                    role: Role::System,
                    parts: vec![Part::Text { text: system }],
                },
                Message {
                    id: "context".into(),
                    role: Role::User,
                    parts: vec![Part::Text { text: user }],
                },
            ],
            tools_allowed: false,
            structured: None,
            cancellation: cancellation.clone(),
        };
        let stream = tokio::select! {
            _ = cancellation.cancelled() => return Err(ServiceError::Cancelled),
            result = provider.stream(request) => result?,
        };
        let output = consume(stream, &cancellation, 0, &observe).await?;
        if !output.tools.is_empty() {
            return Err(failure(
                "Summary provider returned an unexpected tool call.",
            ));
        }
        if output.text.trim().is_empty() {
            return Err(failure(
                "Summary provider returned no content; existing summary preserved.",
            ));
        }
        if cancellation.is_cancelled() {
            return Err(ServiceError::Cancelled);
        }
        if (self.capture_active)(&base.session_id) {
            return Err(ServiceError::Busy);
        }
        let body: Arc<str> = summary_document(&output.text)?.to_string().into();
        if cancellation.is_cancelled() {
            return Err(ServiceError::Cancelled);
        }
        let session = base.session_id.clone();
        let saved = self
            .runtime
            .save_document(SaveDocument { base, body })?
            .receive()
            .await?;
        if crate::telemetry::telemetry_enabled()
            && let Some(event) = meeting_note_completion_event(&self.runtime, session).await
        {
            crate::telemetry::track(event, &[]);
        }
        Ok((saved, provider))
    }
}

pub(super) async fn meeting_note_completion_event(
    runtime: &RuntimeHandle,
    session: SessionId,
) -> Option<&'static str> {
    let welcome = async {
        runtime
            .read(CancellationToken::new(), move |services| async move {
                let rows = services
                    .executor
                    .execute(
                        "SELECT CASE WHEN json_valid(event_json) THEN json_extract(event_json, '$.tracking_id') END = ? AS welcome FROM sessions WHERE id = ?".into(),
                        vec![json!(WELCOME_TRACKING_ID), json!(session)],
                    )
                    .await
                    .map_err(failure)?;
                Ok(rows.first().map(|row| row["welcome"] == json!(1)))
            })?
            .receive()
            .await
    }
    .await
    .ok()
    .flatten()?;
    Some(if welcome {
        "welcome_meeting_note_completed"
    } else {
        "meeting_note_completed"
    })
}

pub(super) fn summary_document(markdown: &str) -> Result<Value> {
    let mut document = grail_tiptap::md_to_tiptap_json(markdown).map_err(failure)?;
    if let Some(blocks) = document.get_mut("content").and_then(Value::as_array_mut) {
        let mut spaced = Vec::with_capacity(blocks.len());
        for block in blocks.drain(..) {
            if block["type"] == "heading"
                && spaced
                    .last()
                    .is_some_and(|previous: &Value| previous["type"] != "heading")
            {
                spaced.push(json!({ "type": "paragraph" }));
            }
            spaced.push(block);
        }
        *blocks = spaced;
    }
    Ok(document)
}

impl AiServices {
    pub async fn generate(
        &self,
        session: SessionId,
        system: String,
        prompt: String,
        structured: Option<Structured>,
        cancellation: CancellationToken,
        observe: StreamObserver,
    ) -> Result<String> {
        if system.len() + prompt.len() > MAX_TEXT {
            return Err(failure("Prompt exceeds the bounded provider input."));
        }
        let provider = tokio::select! {
            _ = cancellation.cancelled() => return Err(ServiceError::Cancelled),
            result = (self.resolve)(session.clone()) => result?,
        };
        generate_with(
            provider.as_ref(),
            session,
            system,
            prompt,
            structured,
            cancellation,
            observe,
        )
        .await
    }
}

pub async fn generate_with(
    provider: &dyn ProviderAdapter,
    session: SessionId,
    system: String,
    prompt: String,
    structured: Option<Structured>,
    cancellation: CancellationToken,
    observe: StreamObserver,
) -> Result<String> {
    if system.len() + prompt.len() > MAX_TEXT {
        return Err(failure("Prompt exceeds the bounded provider input."));
    }
    let request = Request {
        session,
        messages: vec![
            Message {
                id: "system".into(),
                role: Role::System,
                parts: vec![Part::Text { text: system }],
            },
            Message {
                id: "prompt".into(),
                role: Role::User,
                parts: vec![Part::Text { text: prompt }],
            },
        ],
        tools_allowed: false,
        structured,
        cancellation: cancellation.clone(),
    };
    let stream = tokio::select! {
        _ = cancellation.cancelled() => return Err(ServiceError::Cancelled),
        result = provider.stream(request) => result?,
    };
    let output = consume(stream, &cancellation, 0, &observe).await?;
    match output.tools.into_iter().next() {
        Some((_, name, input)) if name == "json" => Ok(input.to_string()),
        Some(_) => Err(failure("Provider returned an unexpected tool call.")),
        None => Ok(output.text),
    }
}

pub fn record_enhancement_result<T>(
    is_auto: bool,
    provider: &str,
    model: &str,
    used_template: bool,
    latency: std::time::Duration,
    result: &Result<T>,
) {
    let latency_ms = json!(latency.as_millis() as u64);
    match result {
        Ok(_) => {
            crate::telemetry::track(
                "note_enhanced",
                &[
                    ("is_auto", json!(is_auto)),
                    ("llm_provider", json!(provider)),
                    ("llm_model", json!(model)),
                    ("used_template", json!(used_template)),
                    ("summary_latency_ms", latency_ms),
                ],
            );
            if used_template {
                crate::telemetry::track(
                    "template_applied",
                    &[(
                        "entry_point",
                        json!(if is_auto { "auto_enhance" } else { "enhance" }),
                    )],
                );
            }
        }
        Err(ServiceError::Cancelled | ServiceError::Busy) => {}
        Err(error) => {
            let [failure_stage, error_code, retryable, attempt] =
                crate::telemetry::failure_properties(error, "generation");
            crate::telemetry::track(
                "enhancement_failed",
                &[
                    ("is_auto", json!(is_auto)),
                    ("llm_provider", json!(provider)),
                    ("summary_latency_ms", latency_ms),
                    failure_stage,
                    error_code,
                    retryable,
                    attempt,
                ],
            );
            crate::telemetry::capture_operational_error(
                "note_enhancement",
                Some("generation"),
                &error.to_string(),
                Some(provider),
                None,
            );
        }
    }
}

pub struct SummaryContext {
    pub system: grail_template_app::EnhanceSystem,
    pub user: grail_template_app::EnhanceUser,
}

struct Output {
    text: String,
    reasoning: String,
    tools: Vec<(String, String, Value)>,
}

async fn consume(
    mut stream: BoxStream<'static, Result<ProviderEvent>>,
    cancellation: &CancellationToken,
    task: u64,
    observe: &StreamObserver,
) -> Result<Output> {
    let mut output = Output {
        text: String::new(),
        reasoning: String::new(),
        tools: Vec::new(),
    };
    let mut projected_text = String::new();
    let mut projected_reasoning = String::new();
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(33));
    loop {
        tokio::select! {
            _ = cancellation.cancelled() => return Err(ServiceError::Cancelled),
            _ = interval.tick() => {
                if !projected_text.is_empty() || !projected_reasoning.is_empty() {
                    observe(StreamUpdate { task, text: std::mem::take(&mut projected_text), reasoning: std::mem::take(&mut projected_reasoning), tools: Vec::new() });
                }
            }
            event = stream.next() => match event {
                Some(Ok(ProviderEvent::Text(text))) => { projected_text.push_str(&text); output.text.push_str(&text); }
                Some(Ok(ProviderEvent::Reasoning(text))) => { projected_reasoning.push_str(&text); output.reasoning.push_str(&text); }
                Some(Ok(ProviderEvent::Tool { call_id, name, input })) => output.tools.push((call_id, name, input)),
                Some(Err(error)) => return Err(error),
                None => break,
            },
        }
        if output.text.len() + output.reasoning.len() > MAX_TEXT || output.tools.len() > 32 {
            return Err(failure("Provider output exceeds safe stream bounds."));
        }
    }
    if !projected_text.is_empty() || !projected_reasoning.is_empty() {
        observe(StreamUpdate {
            task,
            text: projected_text,
            reasoning: projected_reasoning,
            tools: Vec::new(),
        });
    }
    Ok(output)
}
