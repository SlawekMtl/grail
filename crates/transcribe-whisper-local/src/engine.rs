use std::path::Path;

use grail_transcribe_core::{Engine, EngineError, TARGET_SAMPLE_RATE, Window, WindowText};

use crate::service::{build_model_with_languages, load_model};

const MAX_WINDOW_SAMPLES: usize = TARGET_SAMPLE_RATE as usize * 25;

pub struct WhisperEngine {
    model: grail_whisper_local::Whisper,
}

impl WhisperEngine {
    pub fn new(
        model_path: &Path,
        languages: Vec<grail_whisper::Language>,
    ) -> Result<Self, crate::Error> {
        let loaded = load_model(model_path)?;
        Ok(Self {
            model: build_model_with_languages(&loaded, languages)?,
        })
    }
}

impl Engine for WhisperEngine {
    fn id(&self) -> &str {
        "whispercpp"
    }

    fn max_window_samples(&self) -> usize {
        MAX_WINDOW_SAMPLES
    }

    fn transcribe_window(&mut self, window: Window<'_>) -> Result<WindowText, EngineError> {
        let segments = self
            .model
            .transcribe(window.samples)
            .map_err(|error| EngineError(error.to_string()))?;
        Ok(WindowText {
            text: segments
                .iter()
                .map(|segment| segment.text().trim())
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
            timings: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use grail_transcribe_core::conformance::{check, fixtures};

    use super::*;

    #[test]
    #[ignore = "needs a whisper.cpp model at GRAIL_WHISPER_MODEL; FAS-425"]
    fn whisper_returns_every_window_of_speech() {
        let model = std::env::var("GRAIL_WHISPER_MODEL").expect("GRAIL_WHISPER_MODEL");
        let mut engine =
            WhisperEngine::new(Path::new(&model), vec![grail_whisper::Language::En]).unwrap();
        for fixture in fixtures() {
            let problems = check(&mut engine, &fixture, Some("en"), 0.3);
            assert!(problems.is_empty(), "{}: {problems:?}", fixture.name);
        }
    }
}
