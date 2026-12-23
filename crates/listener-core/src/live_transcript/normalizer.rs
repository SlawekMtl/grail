#[derive(Default)]
pub(super) enum TranscriptNormalizer {
    Nari,
    ElevenLabs,
    #[default]
    Passthrough,
}

impl TranscriptNormalizer {
    pub(super) fn for_provider(provider_name: &str) -> Self {
        match provider_name {
            "nari" => Self::Nari,
            "elevenlabs" => Self::ElevenLabs,
            _ => Self::Passthrough,
        }
    }

    pub(super) fn finalize_partials(&self) -> bool {
        matches!(self, Self::Passthrough)
    }

    pub(super) fn flush_partials(&self) -> bool {
        !matches!(self, Self::Nari | Self::ElevenLabs)
    }
}
