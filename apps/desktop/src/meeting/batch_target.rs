use desktop_runtime::{Result, ServiceError};
use grail_listener2_core::BatchProvider;

use super::config::{
    Preferences, ProviderServices, Setup, batch_provider, is_local, normalize_keywords,
};

fn failed(message: impl Into<String>) -> ServiceError {
    ServiceError::Failed(message.into().into())
}

#[derive(Clone, Debug)]
pub struct Target {
    pub provider: BatchProvider,
    pub model: String,
    pub base_url: String,
    pub api_key: String,
    pub replaced: Option<String>,
}

impl Target {
    pub fn languages(&self, request: &Request) -> Vec<grail_language::Language> {
        request.languages()
    }

    fn same(&self, other: &Self) -> bool {
        std::mem::discriminant(&self.provider) == std::mem::discriminant(&other.provider)
            && self.model == other.model
    }
}

pub struct Selected {
    pub target: Option<Target>,
    pub label: String,
    pub supported: bool,
    pub unavailable_here: bool,
}

pub fn choose(selected: Selected, fallback: Option<Target>) -> Result<Target> {
    let use_selected = selected.supported
        || fallback
            .as_ref()
            .zip(selected.target.as_ref())
            .is_some_and(|(fallback, target)| fallback.same(target));
    let target = if use_selected {
        selected.target.clone().or(fallback)
    } else {
        fallback.map(|fallback| Target {
            replaced: Some(format!(
                "{} is not available for batch transcription. Using {} instead.",
                selected.label,
                match fallback.provider {
                    BatchProvider::Soniqo => "Soniqo batch transcription",
                    _ => "on-device transcription",
                }
            )),
            ..fallback
        })
    };
    target.ok_or_else(|| {
        failed(if selected.target.is_some() && !selected.unavailable_here {
            format!(
                "{} is not available for batch transcription with the selected languages. Choose languages it supports, or configure another speech-to-text provider.",
                selected.label
            )
        } else {
            format!(
                "{} is not available for batch transcription on this platform. Configure a batch-capable speech-to-text provider.",
                selected.label
            )
        })
    })
}

const LOCAL_AVAILABLE: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

fn language_provider(provider: &str) -> &str {
    match provider {
        "local_file" => "grail",
        "custom" | "cloudflare_workers_ai" => "deepgram",
        "apple_speech" => "apple-speech",
        provider => provider,
    }
}

pub struct Request {
    pub preferences: Preferences,
}

impl Request {
    pub fn keywords(&self) -> Vec<String> {
        let mut keywords = self
            .preferences
            .strings("personalization_dictionary_terms")
            .unwrap_or_default();
        normalize_keywords(&mut keywords);
        keywords
    }

    pub fn languages(&self) -> Vec<grail_language::Language> {
        self.preferences.languages().unwrap_or_default()
    }
}

pub(crate) async fn target(services: &ProviderServices, request: &Request) -> Result<Target> {
    let preferences = &request.preferences;
    let provider = preferences.text("current_stt_provider");
    let model = preferences.text("current_stt_model");
    let label = if model.is_empty() && provider.is_empty() {
        "the selected speech-to-text provider".to_owned()
    } else if model.is_empty() {
        provider.clone()
    } else {
        model.clone()
    };
    let unavailable_here = if provider == "local_file" || model == "local-file" {
        crate::product::local::whisper::unavailable().is_some()
    } else {
        is_local(&provider) && !LOCAL_AVAILABLE
    };
    let batch = batch_provider(&provider).ok();
    let mut setup = provider.is_empty().then_some(Setup::Provider);
    let target = match (&batch, unavailable_here) {
        (Some(batch), false) => match services.connection(preferences, true).await {
            Ok(connection) => Some(Target {
                provider: batch.clone(),
                model: connection.model,
                base_url: connection.base_url,
                api_key: String::new(),
                replaced: None,
            }),
            Err(error) => {
                setup = setup.or(Setup::of(&error));
                None
            }
        },
        _ => None,
    };
    let languages_supported = grail_listener2_core::is_supported_languages_batch(
        language_provider(&provider),
        Some(&model),
        &request.languages(),
    )
    .unwrap_or(true);
    let supported = target.is_some() && languages_supported;
    let fallback = if supported {
        None
    } else if setup == Some(Setup::Provider) || provider == "zoom_scribe" {
        services
            .ready_on_device(preferences, true)
            .await
            .and_then(|connection| {
                Some(Target {
                    provider: batch_provider(&connection.provider).ok()?,
                    model: connection.model,
                    base_url: connection.base_url,
                    api_key: String::new(),
                    replaced: None,
                })
            })
    } else {
        LOCAL_AVAILABLE.then(|| Target {
            provider: BatchProvider::Soniqo,
            model: "soniqo-parakeet-batch".into(),
            base_url: "soniqo://local".into(),
            api_key: String::new(),
            replaced: None,
        })
    };
    if setup == Some(Setup::Model)
        && is_local(&provider)
        && languages_supported
        && fallback
            .as_ref()
            .is_some_and(|fallback| matches!(fallback.provider, BatchProvider::Grail))
    {
        return Err(Setup::Model.into());
    }
    choose(
        Selected {
            target,
            label,
            supported,
            unavailable_here,
        },
        fallback,
    )
    .map_err(|error| setup.map_or(error, Into::into))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(provider: BatchProvider, model: &str) -> Target {
        Target {
            provider,
            model: model.into(),
            base_url: "https://example.test".into(),
            api_key: "key".into(),
            replaced: None,
        }
    }

    fn selected(target: Option<Target>, supported: bool) -> Selected {
        Selected {
            target,
            label: "nova-3".into(),
            supported,
            unavailable_here: false,
        }
    }

    #[test]
    fn the_selected_provider_is_used_only_when_it_supports_the_languages() {
        let deepgram = target(BatchProvider::Deepgram, "nova-3");
        let soniqo = target(BatchProvider::Soniqo, "soniqo-parakeet-batch");
        let model = |target: Result<Target>| target.unwrap().model;
        assert_eq!(
            model(choose(
                selected(Some(deepgram.clone()), true),
                Some(soniqo.clone())
            )),
            "nova-3"
        );
        let replaced = choose(
            selected(Some(deepgram.clone()), false),
            Some(soniqo.clone()),
        )
        .unwrap();
        assert_eq!(replaced.model, "soniqo-parakeet-batch");
        assert_eq!(
            replaced.replaced.as_deref(),
            Some(
                "nova-3 is not available for batch transcription. Using Soniqo batch transcription instead."
            )
        );
        assert_eq!(
            model(choose(selected(None, false), Some(soniqo))),
            "soniqo-parakeet-batch"
        );
        let error = choose(selected(Some(deepgram), false), None).unwrap_err();
        assert!(error.to_string().contains(
            "nova-3 is not available for batch transcription with the selected languages"
        ));
        let mut local = selected(Some(target(BatchProvider::Soniqo, "soniqo-x")), false);
        local.unavailable_here = true;
        assert!(
            choose(local, None)
                .unwrap_err()
                .to_string()
                .contains("on this platform")
        );
    }
}
