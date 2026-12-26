use std::sync::Arc;

use desktop_runtime::{Result, ServiceError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Microphone,
    SystemAudio,
}

#[derive(Clone, Debug)]
pub enum Status {
    Granted,
    Denied(String),
}

pub const NOT_REQUESTED: &str = "Not requested yet";

fn probed(result: std::result::Result<(), impl std::fmt::Display>) -> Status {
    match result {
        Ok(()) => Status::Granted,
        Err(error) => Status::Denied(error.to_string()),
    }
}

#[derive(Clone)]
pub struct NativePermissions {
    audio: Arc<dyn grail_audio::AudioProvider>,
}

impl NativePermissions {
    pub fn new(audio: Arc<dyn grail_audio::AudioProvider>) -> Self {
        Self { audio }
    }

    pub fn check(&self, permission: Permission) -> Status {
        match permission {
            Permission::Microphone => self.microphone(),
            Permission::SystemAudio => self.system_audio(),
        }
    }

    fn microphone(&self) -> Status {
        probed(self.audio.probe_mic(None))
    }

    fn system_audio(&self) -> Status {
        probed(self.audio.probe_speaker())
    }

    pub fn request(&self, permission: Permission) -> Status {
        if super::os::headless() {
            return self.check(permission);
        }
        match permission {
            Permission::SystemAudio => {
                let stop = self.audio.play_silence();
                if let Err(error) = self.audio.probe_speaker() {
                    tracing::warn!(%error, "system audio probe failed");
                }
                let _ = stop.send(());
                self.check(permission)
            }
            Permission::Microphone => self.check(permission),
        }
    }

    pub fn open_settings(&self) -> Result<()> {
        super::os::open("ms-settings:privacy-microphone")
            .map_err(|e| ServiceError::Failed(e.to_string().into()))
    }
}
