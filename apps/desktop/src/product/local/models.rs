use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use desktop_runtime::Result;
use grail_local_model::LocalModel;
use grail_model_downloader::{DownloadStatus, ModelDownloadManager, ModelDownloaderRuntime};

use super::failure;

pub(crate) const MODEL_NOT_DOWNLOADED: &str =
    "Download the model with Add model before starting it";

struct DownloadRuntime {
    directory: PathBuf,
    progress: Mutex<HashMap<LocalModel, DownloadStatus>>,
}

impl ModelDownloaderRuntime<LocalModel> for DownloadRuntime {
    fn models_base(&self) -> std::result::Result<PathBuf, grail_model_downloader::Error> {
        Ok(self.directory.clone())
    }
    fn emit_progress(&self, model: &LocalModel, status: DownloadStatus) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.insert(model.clone(), status);
        }
    }
}

pub struct ModelService {
    downloader: ModelDownloadManager<LocalModel>,
    runtime: Arc<DownloadRuntime>,
    whisper: super::whisper::Engine,
    capture_active: Arc<dyn Fn() -> bool + Send + Sync>,
}

#[derive(Clone, Debug)]
pub struct ModelState {
    pub model: LocalModel,
    pub installed: bool,
    pub in_use: bool,
    pub progress: Option<DownloadStatus>,
    pub unavailable: Option<&'static str>,
}

impl ModelService {
    pub fn new(directory: PathBuf) -> Self {
        let runtime = Arc::new(DownloadRuntime {
            directory,
            progress: Mutex::new(HashMap::new()),
        });
        Self {
            downloader: ModelDownloadManager::new(runtime.clone()),
            runtime,
            whisper: super::whisper::Engine::default(),
            capture_active: Arc::new(|| false),
        }
    }

    pub fn with_capture_active(
        mut self,
        capture_active: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        self.capture_active = capture_active;
        self
    }

    pub fn is_in_process_busy(&self) -> bool {
        (self.capture_active)()
    }

    pub fn registry() -> Vec<LocalModel> {
        super::whisper::MODELS.map(LocalModel::Whisper).to_vec()
    }

    pub fn active_downloads(&self) -> Vec<(String, u8)> {
        let mut downloads = self
            .runtime
            .progress
            .lock()
            .map(|progress| {
                progress
                    .iter()
                    .filter_map(|(model, status)| match status {
                        DownloadStatus::Downloading(percent) => {
                            Some((model.display_name(), *percent))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        downloads.sort();
        downloads
    }

    pub fn resolve(key: &str) -> Result<LocalModel> {
        Self::registry()
            .into_iter()
            .find(|m| m.cli_name() == key)
            .ok_or_else(|| failure("Unknown or unsupported model"))
    }

    pub fn unavailable(&self) -> Option<&'static str> {
        super::whisper::unavailable()
    }

    fn ensure_available(&self) -> Result<()> {
        match self.unavailable() {
            Some(reason) => Err(failure(format!(
                "On-device Whisper can't run on this computer: {reason}"
            ))),
            None => Ok(()),
        }
    }

    pub async fn state(&self, model: LocalModel) -> Result<ModelState> {
        let unavailable = self.unavailable();
        let installed = self
            .downloader
            .is_downloaded(&model)
            .await
            .map_err(failure)?;
        Ok(ModelState {
            in_use: self.is_in_process_busy(),
            progress: self
                .runtime
                .progress
                .lock()
                .map_err(|_| failure("Model state lock poisoned"))?
                .get(&model)
                .cloned(),
            model,
            installed,
            unavailable,
        })
    }

    pub async fn download(&self, model: LocalModel) -> Result<()> {
        self.ensure_available()?;
        self.downloader.download(&model).await.map_err(failure)
    }

    pub async fn cancel(&self, model: LocalModel) -> Result<()> {
        if self.is_in_process_busy() {
            return Err(failure(
                "Finish the active recording before changing or resetting this model",
            ));
        }
        self.downloader
            .cancel_download(&model)
            .await
            .map(|_| ())
            .map_err(failure)
    }

    pub async fn delete(&self, model: LocalModel) -> Result<()> {
        if self.is_in_process_busy() {
            return Err(failure(
                "Finish the active recording before deleting this model",
            ));
        }
        self.cancel(model.clone()).await?;
        self.downloader.delete(&model).await.map_err(failure)
    }

    pub async fn start(&self, model: LocalModel) -> Result<String> {
        self.ensure_available()?;
        if !self.state(model.clone()).await?.installed {
            return Err(failure(MODEL_NOT_DOWNLOADED));
        }
        self.whisper
            .start(&model.install_path(&self.runtime.directory))
            .await
    }

    pub async fn start_file(&self, path: &std::path::Path) -> Result<String> {
        self.whisper.start(path).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn model_delete_and_cancel_reject_while_capture_is_active() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let directory = tempfile::tempdir().unwrap();
        let capturing = Arc::new(AtomicBool::new(true));
        let capture_flag = capturing.clone();
        let service = ModelService::new(directory.path().to_owned())
            .with_capture_active(Arc::new(move || capture_flag.load(Ordering::SeqCst)));

        let model = LocalModel::Whisper(super::super::whisper::MODELS[0].clone());
        let delete_err = service.delete(model.clone()).await.unwrap_err().to_string();
        assert!(delete_err.contains("recording"), "{delete_err}");
        let cancel_err = service.cancel(model.clone()).await.unwrap_err().to_string();
        assert!(cancel_err.contains("recording"), "{cancel_err}");
        assert!(service.state(model.clone()).await.unwrap().in_use);

        capturing.store(false, Ordering::SeqCst);
        assert!(!service.state(model).await.unwrap().in_use);
    }
}
