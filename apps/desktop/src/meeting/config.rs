use std::{path::PathBuf, sync::Arc};

use desktop_runtime::{Result, RuntimeHandle, ServiceError, SessionId};
use futures::future::BoxFuture;
use grail_listener_core::{
    TranscriptionMode,
    actors::{SessionParams, resolve_transcription_mode},
};
use grail_listener2_core::{BatchParams, BatchProvider};
use serde_json::{Value, json};

use super::{
    capture::{CaptureConfig, StartResolver},
    model::{Retention, failure},
    recovery::RecoveryResolver,
};
use crate::product::settings;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    Stt,
    Llm,
}

impl ProviderKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Stt => "stt",
            Self::Llm => "llm",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    Provider,
    Model,
    OnCommand,
}

impl Setup {
    pub const fn message(self) -> &'static str {
        match self {
            Self::Provider => "Transcription isn't set up. Choose a provider in Settings.",
            Self::Model => {
                "Your on-device transcription model isn't downloaded yet. Download it in Settings."
            }
            Self::OnCommand => "Recording saves audio only.",
        }
    }

    pub fn saved_audio_message(self, cx: &gpui::App) -> String {
        crate::i18n::tf(
            "{0} The audio is saved, so you can transcribe it after the meeting.",
            &[("0", crate::i18n::t(self.message(), cx))],
            cx,
        )
    }

    pub fn of(error: &ServiceError) -> Option<Self> {
        let ServiceError::Failed(message) = error else {
            return None;
        };
        [Self::Provider, Self::Model]
            .into_iter()
            .find(|setup| setup.message() == message.as_ref())
    }
}

impl From<Setup> for ServiceError {
    fn from(setup: Setup) -> Self {
        failure(setup.message())
    }
}

pub struct LocalRequest {
    pub model: String,
    pub file: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OnDeviceStatus {
    pub installed_stt_models: std::collections::BTreeSet<String>,
    pub stt_downloads: std::collections::BTreeMap<String, grail_model_downloader::DownloadStatus>,
}

pub type OnDeviceResolver = Arc<dyn Fn() -> BoxFuture<'static, OnDeviceStatus> + Send + Sync>;

pub type LocalResolver =
    Arc<dyn Fn(LocalRequest) -> BoxFuture<'static, Result<String>> + Send + Sync>;

#[derive(Clone)]
pub struct ProviderServices {
    pub runtime: RuntimeHandle,
    pub local: LocalResolver,
    pub on_device: OnDeviceResolver,
}

#[derive(Default)]
pub struct Connection {
    pub provider: String,
    pub model: String,
    pub base_url: String,
}

pub struct Preferences {
    values: settings::Snapshot,
}

impl Preferences {
    pub fn value(&self, key: &str) -> &Value {
        self.values.get(key).map_or(&Value::Null, |v| &v.value)
    }

    pub fn text(&self, key: &str) -> String {
        self.value(key).as_str().unwrap_or_default().trim().into()
    }

    pub fn managed(&self, key: &str) -> bool {
        self.values
            .get(key)
            .is_some_and(|setting| setting.source == "Managed")
    }

    pub fn strings(&self, key: &str) -> Result<Vec<String>> {
        let value = self.value(key);
        match value {
            Value::String(text) if text.is_empty() => Ok(Vec::new()),
            Value::String(text) => serde_json::from_str(text).map_err(failure),
            Value::Array(_) => serde_json::from_value(value.clone()).map_err(failure),
            _ => Ok(Vec::new()),
        }
    }

    pub fn languages(&self) -> Result<Vec<grail_language::Language>> {
        let mut languages: Vec<grail_language::Language> = Vec::new();
        for value in [self.text("ai_language")]
            .into_iter()
            .chain(self.strings("spoken_languages")?)
        {
            if let Ok(language) = value.parse::<grail_language::Language>()
                && !languages
                    .iter()
                    .any(|seen| seen.iso639() == language.iso639())
            {
                languages.push(language);
            }
        }
        Ok(languages)
    }
}

pub async fn preferences(runtime: &RuntimeHandle) -> Result<Preferences> {
    runtime.submit(|services| async move {
        let rows = services.executor.execute(
            format!("SELECT id, CASE WHEN length(CAST(value_json AS BLOB)) <= 524288 THEN value_json END AS value_json, length(CAST(value_json AS BLOB)) > 524288 AS oversized, 0 AS source_rank FROM app_settings WHERE id NOT LIKE 'capture_%' AND id NOT LIKE 'gpui_%' AND id NOT LIKE 'session_audio_retention_exempt:%' UNION ALL SELECT id, CASE WHEN length(CAST(value_json AS BLOB)) <= 524288 THEN value_json END, length(CAST(value_json AS BLOB)) > 524288, 1 FROM synced_preferences WHERE {} UNION ALL SELECT id, NULL, 0, 2 FROM managed_app_settings", settings::OWN_SYNCED_PREFERENCES),
            vec![],
        ).await.map_err(failure)?;
        Ok(Preferences { values: settings::decode(&rows)? })
    })?.receive().await
}

impl ProviderServices {
    pub fn ai_services(
        &self,
        capture_active: super::ai::CaptureActivity,
    ) -> Result<super::ai_view::AiViewServices> {
        Ok(super::ai_view::AiViewServices {
            ai: Arc::new(super::ai::AiServices::new(
                self.runtime.clone(),
                self.ai_resolver(),
                capture_active,
            )?),
        })
    }

    pub fn start_resolver(&self) -> StartResolver {
        let services = self.clone();
        Arc::new(move |session| {
            let services = services.clone();
            Box::pin(async move { services.record(session).await })
        })
    }

    #[cfg(test)]
    pub(crate) fn live_start_resolver(&self) -> StartResolver {
        let services = self.clone();
        Arc::new(move |session| {
            let services = services.clone();
            Box::pin(async move { services.capture_live(session).await })
        })
    }

    pub fn recovery_resolver(&self) -> RecoveryResolver {
        let services = self.clone();
        Arc::new(move |session, path| {
            let services = services.clone();
            Box::pin(async move { services.batch(session, path).await })
        })
    }

    pub async fn connection(&self, preferences: &Preferences) -> Result<Connection> {
        let provider = preferences.text("current_stt_provider");
        let model = preferences.text("current_stt_model");
        if provider.is_empty() || model.is_empty() {
            return Err(Setup::Provider.into());
        }
        self.connect(preferences, provider, model).await
    }

    async fn connect(
        &self,
        preferences: &Preferences,
        provider: String,
        model: String,
    ) -> Result<Connection> {
        if !is_local(&provider) {
            return Err(Setup::Provider.into());
        }
        let file = if model == "local-file" {
            let path = preferences.text("local_stt_model_path");
            if path.is_empty() {
                return Err(failure(NO_LOCAL_MODEL_FILE));
            }
            Some(PathBuf::from(path))
        } else {
            None
        };
        let base_url = (self.local)(LocalRequest {
            model: model.clone(),
            file,
        })
        .await
        .map_err(|error| match &error {
            ServiceError::Failed(message)
                if message.as_ref() == crate::product::local::models::MODEL_NOT_DOWNLOADED =>
            {
                Setup::Model.into()
            }
            _ => error,
        })?;
        if base_url.is_empty() {
            return Err(failure("The local model did not return a ready endpoint."));
        }
        Ok(Connection {
            provider,
            model,
            base_url,
        })
    }

    pub async fn record(&self, session: SessionId) -> Result<CaptureConfig> {
        let preferences = preferences(&self.runtime).await?;
        let model = preferences.text("current_stt_model");
        let setup =
            if model == "local-file" || !(self.on_device)().await.installed_stt_models.is_empty() {
                Setup::OnCommand
            } else if model.is_empty() || preferences.text("current_stt_provider").is_empty() {
                Setup::Provider
            } else {
                Setup::Model
            };
        self.capture_config(
            session,
            &preferences,
            Connection::default(),
            Some(setup),
            None,
        )
        .await
    }

    #[cfg(test)]
    pub(crate) async fn capture_live(&self, session: SessionId) -> Result<CaptureConfig> {
        let preferences = preferences(&self.runtime).await?;
        let retention = Retention::from_setting(preferences.value("audio_retention"))?;
        let (connection, setup, substituted) = match self.connection(&preferences).await {
            Ok(connection) => (connection, None, None),
            Err(error) => {
                let Some(setup) = Setup::of(&error) else {
                    return Err(error);
                };
                match self.ready_on_device(&preferences, false).await {
                    Some(connection) => (connection, None, Some(setup)),
                    None if retention != Retention::Never => {
                        (Connection::default(), Some(setup), None)
                    }
                    None => return Err(error),
                }
            }
        };
        self.capture_config(session, &preferences, connection, setup, substituted)
            .await
    }

    async fn capture_config(
        &self,
        session: SessionId,
        preferences: &Preferences,
        connection: Connection,
        setup: Option<Setup>,
        substituted: Option<Setup>,
    ) -> Result<CaptureConfig> {
        let retention = Retention::from_setting(preferences.value("audio_retention"))?;
        let (memo, participants, mut keywords) = self.session_hints(session.clone()).await?;
        let self_human_id = self
            .runtime
            .submit(|services| async move { super::speaker::load_self_identity(&services).await })?
            .receive()
            .await?
            .human_id;
        keywords.extend(preferences.strings("personalization_dictionary_terms")?);
        normalize_keywords(&mut keywords);
        let languages = preferences.languages()?;
        let mut params = SessionParams {
            session_id: session.0.to_string(),
            retain_audio: Some(retention != Retention::Never),
            languages,
            onboarding: false,
            transcription_mode: if setup.is_some() {
                TranscriptionMode::Batch
            } else {
                TranscriptionMode::Live
            },
            model: connection.model,
            base_url: connection.base_url,
            api_key: String::new(),
            keywords,
            mic_device: Some(preferences.text("microphone_device")).filter(|s| !s.is_empty()),
            participant_human_ids: participants,
            self_human_id,
            speaker_assignments: Vec::new(),
            capture_started_at_ms: None,
            preserve_existing_archive: false,
        };
        params.transcription_mode = params.effective_transcription_mode();
        Ok(CaptureConfig {
            params,
            provider: connection.provider,
            retention,
            memo,
            recovery: setup.is_none().then(|| self.recovery_resolver()),
            setup,
            substituted,
        })
    }

    pub(crate) async fn ready_on_device(
        &self,
        preferences: &Preferences,
        batch: bool,
    ) -> Option<Connection> {
        let installed = (self.on_device)().await.installed_stt_models;
        let live_only = !batch
            && Retention::from_setting(preferences.value("audio_retention"))
                .is_ok_and(|retention| retention == Retention::Never);
        let languages = preferences.languages().ok()?;
        for provider in crate::product::provider_catalog::STT {
            for model in crate::product::provider_catalog::stt_models(provider.id) {
                if !installed.contains(*model) {
                    continue;
                }
                if let Ok(grail_local_model::LocalModel::Whisper(whisper)) =
                    crate::product::local::models::ModelService::resolve(model)
                {
                    let supported = whisper.supported_languages();
                    if !languages.iter().all(|language| {
                        supported
                            .iter()
                            .any(|whisper| whisper.iso639() == language.iso639())
                    }) {
                        continue;
                    }
                }
                if let Ok(connection) = self
                    .connect(preferences, provider.id.into(), (*model).into())
                    .await
                {
                    if live_only
                        && resolve_transcription_mode(
                            TranscriptionMode::Live,
                            &connection.base_url,
                            &connection.model,
                            &languages,
                        ) == TranscriptionMode::Batch
                    {
                        continue;
                    }
                    return Some(connection);
                }
            }
        }
        None
    }

    pub async fn batch(&self, session: SessionId, path: PathBuf) -> Result<BatchParams> {
        let preferences = preferences(&self.runtime).await?;
        let connection = match self.connection(&preferences).await {
            Err(error) if Setup::of(&error).is_some() => self
                .ready_on_device(&preferences, true)
                .await
                .ok_or(error)?,
            connection => connection?,
        };
        let (_, _, mut keywords) = self.session_hints(session.clone()).await?;
        keywords.extend(preferences.strings("personalization_dictionary_terms")?);
        normalize_keywords(&mut keywords);
        let provider = batch_provider(&connection.provider)?;
        let languages = preferences.languages()?;
        if let Some(adapter) = provider.to_adapter_kind()
            && !adapter.is_supported_languages_batch(&languages, Some(&connection.model))
        {
            return Err(failure(
                "Selected batch model does not support the meeting languages.",
            ));
        }
        Ok(BatchParams {
            session_id: session.0.to_string(),
            provider,
            file_path: path
                .to_str()
                .ok_or_else(|| failure("Audio path is not valid UTF-8."))?
                .into(),
            model: Some(connection.model),
            base_url: connection.base_url,
            api_key: String::new(),
            languages,
            keywords,
            num_speakers: None,
            min_speakers: None,
            max_speakers: None,
            known_speakers: Vec::new(),
        })
    }

    pub(crate) async fn session_hints(
        &self,
        session: SessionId,
    ) -> Result<(String, Vec<String>, Vec<String>)> {
        self.runtime.submit(move |services| async move {
            let rows = services.executor.execute(
                "SELECT s.title, COALESCE(d.body, '') AS memo, COALESCE(d.body_format, 'prosemirror_json') AS body_format FROM sessions s LEFT JOIN session_documents d ON d.session_id = s.id AND d.kind = 'note' AND d.deleted_at IS NULL WHERE s.id = ? AND s.deleted_at IS NULL AND (s.locked = 0 OR s.id IN (SELECT value FROM json_each(?))) LIMIT 1".into(),
                vec![json!(session), super::access::param()],
            ).await.map_err(failure)?;
            let row = rows.first().ok_or_else(|| failure("Meeting is missing or locked."))?;
            let memo = super::context::markdown(row["memo"].as_str().unwrap_or_default(), row["body_format"].as_str().unwrap_or_default())?;
            let mut keywords = vec![row["title"].as_str().unwrap_or_default().into()];
            let participants = services.executor.execute(
                "SELECT p.human_id, COALESCE(NULLIF(h.name, ''), p.display_name) AS name FROM session_participants p LEFT JOIN humans h ON h.id = p.human_id AND h.deleted_at IS NULL WHERE p.session_id = ? AND p.source <> 'excluded' AND p.deleted_at IS NULL ORDER BY p.id LIMIT 500".into(), vec![json!(session)]
            ).await.map_err(failure)?;
            let mut ids = Vec::new();
            for participant in participants {
                if let Some(id) = participant["human_id"].as_str().filter(|id| !id.is_empty()) { ids.push(id.into()); }
                if let Some(name) = participant["name"].as_str() { keywords.push(name.into()); }
            }
            Ok((memo, ids, keywords))
        })?.receive().await
    }
}

pub(crate) const NO_PROVIDER: &str = "Choose a provider and model in settings.";
pub(crate) const NO_LOCAL_MODEL_FILE: &str = "Choose a local transcription model file.";
pub(crate) const NEEDS_SAVED_AUDIO: &str =
    "Grail transcribes from saved audio. Turn on saving recordings in Settings to record.";

pub(crate) fn normalize_keywords(values: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    values.retain_mut(|value| {
        *value = value.trim().to_owned();
        !value.is_empty() && value.len() <= 256 && seen.insert(value.to_lowercase())
    });
    values.truncate(50);
}

pub(crate) fn is_local(provider: &str) -> bool {
    provider == "local_file"
}

pub(crate) fn batch_provider(provider: &str) -> Result<BatchProvider> {
    if is_local(provider) {
        Ok(BatchProvider::WhisperLocal)
    } else {
        Err(Setup::Provider.into())
    }
}
