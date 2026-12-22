use grail_desktop_identity::Channel;
use serde_json::Value;

use crate::platform::package::{BundleType, Os};

const BASE: &str = include_str!("../../../packaging/config/desktop.conf.json");
const STAGING: &str = include_str!("../../../packaging/config/desktop.conf.staging.json");
const NIGHTLY: &str = include_str!("../../../packaging/config/desktop.conf.nightly.json");
const NIGHTLY_MACOS: &str =
    include_str!("../../../packaging/config/desktop.conf.nightly-macos.json");
const STABLE: &str = include_str!("../../../packaging/config/desktop.conf.stable.json");
const STABLE_MACOS: &str = include_str!("../../../packaging/config/desktop.conf.stable-macos.json");

pub const ENDPOINT_OVERRIDE: &str = "GRAIL_NATIVE_UPDATE_URL";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feed {
    pub endpoints: Vec<String>,
    pub target: String,
    pub pubkey: String,
}

fn installer(bundle: BundleType) -> &'static str {
    match bundle {
        BundleType::App => "app",
        BundleType::AppImage => "appimage",
        BundleType::Deb => "deb",
        BundleType::Rpm => "rpm",
        BundleType::Nsis => "nsis",
        BundleType::Msi => "msi",
    }
}

fn os_name(os: Os) -> &'static str {
    match os {
        Os::MacOs => "darwin",
        Os::Linux => "linux",
        Os::Windows => "windows",
    }
}

fn configs(channel: Channel, os: Os) -> &'static [&'static str] {
    match (channel, os) {
        (Channel::Dev, _) => &[],
        (Channel::Staging, _) => &[STAGING],
        (Channel::Nightly, Os::MacOs) => &[NIGHTLY, NIGHTLY_MACOS],
        (Channel::Nightly, _) => &[NIGHTLY],
        (Channel::Stable, Os::MacOs) => &[STABLE, STABLE_MACOS],
        (Channel::Stable, _) => &[STABLE],
    }
}

pub fn feed(
    channel: Channel,
    channel_run: bool,
    os: Os,
    arch: &str,
    bundle: BundleType,
    endpoint_override: Option<String>,
) -> Option<Feed> {
    let mut active = false;
    let mut endpoints = Vec::new();
    let mut pubkey = String::new();
    for source in std::iter::once(&BASE).chain(configs(channel, os)) {
        let config: Value = serde_json::from_str(source).expect("desktop.conf is valid JSON");
        let updater = config
            .get("updater")
            .unwrap_or_else(|| &config["plugins"]["updater"]);
        if let Some(value) = updater["active"].as_bool() {
            active = value;
        }
        if let Some(value) = updater["endpoints"].as_array() {
            endpoints = value
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
        }
        if let Some(value) = updater["pubkey"].as_str() {
            pubkey = value.to_owned();
        }
    }
    match endpoint_override {
        Some(endpoint) => endpoints = vec![endpoint],
        None if !active || !channel_run => return None,
        None => {}
    }
    let (os, installer) = (os_name(os), installer(bundle));
    let endpoints = endpoints
        .into_iter()
        .map(|endpoint| {
            endpoint
                .replace("{{target}}", os)
                .replace("{{arch}}", arch)
                .replace("{{bundle_type}}", installer)
        })
        .collect();
    let target = match bundle {
        BundleType::App => format!("{os}-{arch}"),
        _ => format!("{os}-{arch}-{installer}"),
    };
    Some(Feed {
        endpoints,
        target,
        pubkey,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEFFNUI0ODhBNzhBMTEwQQpSV1FLRVlxbmlMVGxDdXJvaUVTTnlwNEF5R1Bodzh3WThMZUpNMVk4K0hhbnV4TDZ1TFFucC9Gbwo=";

    #[test]
    fn no_channel_reads_an_update_feed_without_an_override() {
        for channel in [
            Channel::Stable,
            Channel::Nightly,
            Channel::Staging,
            Channel::Dev,
        ] {
            for (os, bundle) in [
                (Os::MacOs, BundleType::App),
                (Os::Linux, BundleType::AppImage),
                (Os::Windows, BundleType::Nsis),
            ] {
                assert_eq!(feed(channel, true, os, "x86_64", bundle, None), None);
            }
        }
    }

    #[test]
    fn a_profile_run_reads_no_feed_unless_rehearsing() {
        let stable = |endpoint: Option<&str>| {
            feed(
                Channel::Stable,
                false,
                Os::MacOs,
                "aarch64",
                BundleType::App,
                endpoint.map(str::to_owned),
            )
        };
        assert_eq!(stable(None), None);
        assert_eq!(
            stable(Some(
                "https://feed.example/{{target}}-{{arch}}/{{current_version}}"
            ))
            .unwrap()
            .endpoints,
            ["https://feed.example/darwin-aarch64/{{current_version}}"]
        );
    }

    #[test]
    fn a_rehearsal_endpoint_keeps_the_signing_key_and_tokens() {
        let feed = feed(
            Channel::Staging,
            true,
            Os::Linux,
            "x86_64",
            BundleType::AppImage,
            Some(
                "https://feed.example/{{target}}-{{arch}}-{{bundle_type}}/{{current_version}}"
                    .into(),
            ),
        )
        .unwrap();
        assert_eq!(
            feed.endpoints,
            ["https://feed.example/linux-x86_64-appimage/{{current_version}}"]
        );
        assert_eq!(feed.pubkey, PUBKEY);
    }
}
