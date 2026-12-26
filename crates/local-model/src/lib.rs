use std::path::{Path, PathBuf};

use grail_model_downloader::{DownloadableModel, Error};
pub use grail_whisper_local_model::WhisperModel;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Eq, Hash, PartialEq)]
#[serde(untagged)]
pub enum LocalModel {
    Whisper(WhisperModel),
}

impl std::fmt::Display for LocalModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LocalModel::Whisper(model) => write!(f, "whisper-{model}"),
        }
    }
}

impl LocalModel {
    pub fn cli_name(&self) -> &'static str {
        match self {
            LocalModel::Whisper(WhisperModel::QuantizedTiny) => "whisper-tiny",
            LocalModel::Whisper(WhisperModel::QuantizedTinyEn) => "whisper-tiny-en",
            LocalModel::Whisper(WhisperModel::QuantizedBase) => "whisper-base",
            LocalModel::Whisper(WhisperModel::QuantizedBaseEn) => "whisper-base-en",
            LocalModel::Whisper(WhisperModel::QuantizedSmall) => "whisper-small",
            LocalModel::Whisper(WhisperModel::QuantizedSmallEn) => "whisper-small-en",
            LocalModel::Whisper(WhisperModel::QuantizedLargeTurbo) => "whisper-large-turbo",
        }
    }

    pub fn install_path(&self, models_base: &Path) -> PathBuf {
        match self {
            LocalModel::Whisper(model) => models_base.join("stt").join(model.file_name()),
        }
    }

    pub fn display_name(&self) -> String {
        match self {
            LocalModel::Whisper(model) => model.display_name().to_string(),
        }
    }

    pub fn description(&self) -> String {
        match self {
            LocalModel::Whisper(model) => model.description(),
        }
    }
}

impl DownloadableModel for LocalModel {
    fn download_key(&self) -> String {
        match self {
            LocalModel::Whisper(model) => format!("whisper:{}", model.file_name()),
        }
    }

    fn download_url(&self) -> Option<String> {
        match self {
            LocalModel::Whisper(model) => Some(model.model_url().to_string()),
        }
    }

    fn download_checksum(&self) -> Option<u32> {
        match self {
            LocalModel::Whisper(model) => Some(model.checksum()),
        }
    }

    fn download_destination(&self, models_base: &Path) -> PathBuf {
        match self {
            LocalModel::Whisper(model) => models_base.join("stt").join(model.file_name()),
        }
    }

    fn is_downloaded(&self, models_base: &Path) -> Result<bool, Error> {
        match self {
            LocalModel::Whisper(model) => {
                Ok(models_base.join("stt").join(model.file_name()).exists())
            }
        }
    }

    fn finalize_download(&self, _downloaded_path: &Path, _models_base: &Path) -> Result<(), Error> {
        match self {
            LocalModel::Whisper(_) => Ok(()),
        }
    }

    fn delete_downloaded(&self, models_base: &Path) -> Result<(), Error> {
        match self {
            LocalModel::Whisper(model) => {
                let model_path = models_base.join("stt").join(model.file_name());
                if model_path.exists() {
                    std::fs::remove_file(&model_path)
                        .map_err(|e| Error::DeleteFailed(e.to_string()))?;
                }
                Ok(())
            }
        }
    }
}
