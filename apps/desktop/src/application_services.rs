use std::sync::{Arc, Mutex};

use desktop_runtime::{Result, RuntimeHandle, ServiceError};
use futures::{
    SinkExt,
    channel::{mpsc, oneshot},
    future::BoxFuture,
};
use serde_json::json;

use crate::{
    launch::Storage,
    meeting::{MeetingServices, config::ProviderServices},
    platform::permissions::NativePermissions,
    product::local::{HostEffects, LocalServices, failure, models::ModelService},
};

pub enum HostCommand {
    Flush(oneshot::Sender<Result<()>>),
    Pause(oneshot::Sender<Result<()>>),
    Resume(oneshot::Sender<Result<()>>),
    Relaunch(oneshot::Sender<Result<()>>),
}

pub struct Effects {
    sender: mpsc::Sender<HostCommand>,
    runtime: RuntimeHandle,
    capture: Mutex<Option<Arc<dyn Fn() -> bool + Send + Sync>>>,
}

impl Effects {
    pub fn channel(runtime: RuntimeHandle) -> (Arc<Self>, mpsc::Receiver<HostCommand>) {
        let (sender, receiver) = mpsc::channel(8);
        (
            Arc::new(Self {
                sender,
                runtime,
                capture: Mutex::new(None),
            }),
            receiver,
        )
    }

    pub fn attach(&self, services: &MeetingServices) {
        *self.capture.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(services.capture.active_probe());
    }

    pub fn is_capturing(&self) -> bool {
        let Ok(capture) = self.capture.lock() else {
            return true;
        };
        capture.as_ref().is_some_and(|probe| probe())
    }

    fn idle(&self) -> Result<()> {
        drop(self.capture.lock().map_err(failure)?);
        if self.is_capturing() {
            return Err(failure("Finish the recording before changing models"));
        }
        Ok(())
    }

    fn request(
        &self,
        command: fn(oneshot::Sender<Result<()>>) -> HostCommand,
    ) -> BoxFuture<'static, Result<()>> {
        let mut sender = self.sender.clone();
        Box::pin(async move {
            let (reply, receive) = oneshot::channel();
            sender
                .send(command(reply))
                .await
                .map_err(|_| ServiceError::Closed)?;
            receive.await.map_err(|_| ServiceError::Closed)?
        })
    }
}

impl HostEffects for Effects {
    fn flush_drafts(&self) -> BoxFuture<'static, Result<()>> {
        self.request(HostCommand::Flush)
    }
    fn pause_writers(&self) -> BoxFuture<'static, Result<()>> {
        self.request(HostCommand::Pause)
    }
    fn resume_writers(&self) -> BoxFuture<'static, Result<()>> {
        self.request(HostCommand::Resume)
    }
    fn relaunch(&self) -> BoxFuture<'static, Result<()>> {
        self.request(HostCommand::Relaunch)
    }

    fn use_model(
        &self,
        model: grail_local_model::LocalModel,
        _: String,
    ) -> BoxFuture<'static, Result<()>> {
        let idle = self.idle();
        let runtime = self.runtime.clone();
        Box::pin(async move {
            idle?;
            runtime.submit(move |services| async move {
                let statements = [
                    ("current_stt_provider", "local_file".to_owned()),
                    ("current_stt_model", model.cli_name().to_owned()),
                ].into_iter().map(|(key, value)| grail_db_execute::TransactionStatement {
                    sql: "INSERT INTO app_settings (id,value_json,updated_at) VALUES (?,?,strftime('%Y-%m-%dT%H:%M:%fZ','now')) ON CONFLICT(id) DO UPDATE SET value_json=excluded.value_json,updated_at=excluded.updated_at".into(),
                    params: vec![json!(key), json!(json!(value).to_string())], expected_rows_affected: Some(1),
                }).collect();
                services.executor.execute_transaction(statements).await.map_err(failure)?;
                Ok(())
            })?.receive().await
        })
    }
}

pub struct NativeServices {
    pub local: Arc<LocalServices>,
    pub providers: ProviderServices,
}

impl NativeServices {
    pub async fn new(
        runtime: RuntimeHandle,
        storage: Storage,
        effects: Arc<Effects>,
    ) -> Result<Self> {
        let shipping_store = storage.shipping_store();
        let profile = storage.root;
        let capture_effects = Arc::downgrade(&effects);
        let models = Arc::new(
            ModelService::new(profile.join("models")).with_capture_active(Arc::new(move || {
                capture_effects
                    .upgrade()
                    .is_some_and(|effects| effects.is_capturing())
            })),
        );
        let model_runtime = runtime.clone();
        let model_service = models.clone();
        let on_device_runtime = runtime.clone();
        let on_device_models = models.clone();
        let providers = ProviderServices {
            runtime: runtime.clone(),
            local: Arc::new(move |request| {
                let models = model_service.clone();
                let runtime = model_runtime.clone();
                Box::pin(async move {
                    runtime
                        .service(move |_| async move {
                            if let Some(path) = request.file {
                                return models.start_file(&path).await;
                            }
                            models.start(ModelService::resolve(&request.model)?).await
                        })?
                        .receive()
                        .await
                })
            }),
            on_device: Arc::new(move || {
                let runtime = on_device_runtime.clone();
                let models = on_device_models.clone();
                Box::pin(async move {
                    let result = async {
                        runtime
                            .service(move |services| async move {
                                tokio::select! {
                                    biased;
                                    _ = services.shutdown_requested.cancelled() => {
                                        Err(ServiceError::Cancelled)
                                    }
                                    status = on_device_status(models) => status,
                                }
                            })?
                            .receive()
                            .await
                    }
                    .await;
                    result.unwrap_or_default()
                })
            }),
        };
        let local = Arc::new(LocalServices {
            runtime,
            host: effects,
            permissions: NativePermissions::new(Arc::new(grail_audio_actual::ActualAudio)),
            models,
            storage_root: profile,
            database_dir: storage.database_dir.clone(),
            storage_pointer: storage.pointer,
            shipping_store,
        });
        Ok(Self { local, providers })
    }
}

async fn on_device_status(
    models: Arc<ModelService>,
) -> Result<crate::meeting::config::OnDeviceStatus> {
    let mut installed_stt_models = std::collections::BTreeSet::new();
    let mut stt_downloads = std::collections::BTreeMap::new();
    for model in ModelService::registry() {
        let Ok(state) = models.state(model.clone()).await else {
            continue;
        };
        if state.installed {
            installed_stt_models.insert(model.cli_name().to_owned());
        }
        if let Some(progress) = state.progress {
            stt_downloads.insert(model.cli_name().to_owned(), progress);
        }
    }
    Ok(crate::meeting::config::OnDeviceStatus {
        installed_stt_models,
        stt_downloads,
    })
}
