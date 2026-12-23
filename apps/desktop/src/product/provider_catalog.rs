pub struct ProviderInfo {
    pub id: &'static str,
    pub name: &'static str,
}

pub const STT: &[ProviderInfo] = &[ProviderInfo {
    id: "local_file",
    name: "Whisper",
}];

pub const LLM: &[ProviderInfo] = &[ProviderInfo {
    id: crate::meeting::claude_code::PROVIDER,
    name: "Claude Code",
}];

pub fn stt_models(provider: &str) -> &'static [&'static str] {
    match provider {
        "local_file" => &[
            "whisper-tiny",
            "whisper-tiny-en",
            "whisper-base",
            "whisper-base-en",
            "whisper-small",
            "whisper-small-en",
            "whisper-large-turbo",
            "local-file",
        ],
        _ => &[],
    }
}

pub fn stt_model_label(model: &str) -> &str {
    match model {
        "local-file" => "whisper.cpp .bin",
        "whisper-tiny" => "Whisper Tiny (Multilingual)",
        "whisper-tiny-en" => "Whisper Tiny (English)",
        "whisper-base" => "Whisper Base (Multilingual)",
        "whisper-base-en" => "Whisper Base (English)",
        "whisper-small" => "Whisper Small (Multilingual)",
        "whisper-small-en" => "Whisper Small (English)",
        "whisper-large-turbo" => "Whisper Large Turbo (Multilingual)",
        _ => model,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_transcription_model_has_a_label() {
        for provider in STT {
            for model in stt_models(provider.id) {
                assert_ne!(stt_model_label(model), *model, "{}/{model}", provider.id);
            }
        }
    }
}
