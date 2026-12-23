use std::sync::{Arc, Mutex};

use desktop_runtime::{
    Result, ServiceError,
    deeplink::{DeepLink, DeepLinkInbox},
};

#[derive(Clone, Default)]
pub struct NativeDeepLinks {
    inbox: Arc<Mutex<DeepLinkInbox>>,
}

impl NativeDeepLinks {
    pub fn receive(&self, raw: &str) -> Result<u64> {
        let scheme = raw.split_once(':').map(|(scheme, _)| scheme).unwrap_or("");
        if !SCHEMES.contains(&scheme) {
            return Err(failure("Unknown deep-link scheme"));
        }
        self.inbox
            .lock()
            .map_err(|_| ServiceError::Closed)?
            .push(raw)
    }

    pub fn pending(&self, shares: bool) -> Result<Vec<(u64, Arc<DeepLink>)>> {
        Ok(self
            .inbox
            .lock()
            .map_err(|_| ServiceError::Closed)?
            .pending(shares)
            .cloned()
            .collect())
    }

    pub fn acknowledge(&self, id: u64) -> Result<bool> {
        Ok(self
            .inbox
            .lock()
            .map_err(|_| ServiceError::Closed)?
            .acknowledge(id))
    }
}

pub const SCHEMES: &[&str] = &[
    "grail",
    "grail-staging",
    "grail-nightly",
    "grail-dev",
    "hyprnote",
    "hyprnote-staging",
    "hyprnote-nightly",
    "hypr",
    "char",
];

fn failure(error: impl std::fmt::Display) -> ServiceError {
    ServiceError::Failed(error.to_string().into())
}

#[cfg(test)]
mod tests {
    use grail_desktop_identity::Channel;

    use super::*;

    #[test]
    fn opens_every_scheme_a_channel_registers_and_nothing_else() {
        let links = NativeDeepLinks::default();
        for channel in Channel::ALL {
            for scheme in channel.schemes() {
                let link = format!("{scheme}://auth/callback?code=test");
                assert!(links.receive(&link).is_ok(), "{link}");
            }
        }
        assert!(links.receive("https://auth/callback?code=test").is_err());
    }
}
