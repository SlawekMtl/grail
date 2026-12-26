use grail_desktop_identity::Channel;

pub const VERSION: &str = version(option_env!("APP_VERSION"), env!("CARGO_PKG_VERSION"));

const fn version(release: Option<&'static str>, cargo: &'static str) -> &'static str {
    match release {
        Some(release) if !release.is_empty() => release,
        _ => cargo,
    }
}

pub fn channel() -> Option<Channel> {
    crate::launch::COMPILED_CHANNEL.and_then(Channel::from_name)
}

const SANDBOX_ID: &str = "com.grail.gpui.sandbox";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppIds {
    pub app_user_model_id: &'static str,
    pub window_class: &'static str,
    pub name: &'static str,
}

impl AppIds {
    pub fn current() -> Self {
        Self::of(channel())
    }

    pub fn of(channel: Option<Channel>) -> Self {
        match channel {
            Some(channel) => Self {
                app_user_model_id: channel.identifier(),
                window_class: channel.executable(),
                name: channel.product_name(),
            },
            None => Self {
                app_user_model_id: SANDBOX_ID,
                window_class: SANDBOX_ID,
                name: "Grail GPUI",
            },
        }
    }
}

pub fn window_app_id() -> Option<String> {
    Some(AppIds::current().window_class.into())
}

pub fn tray_channel(channel: Option<Channel>) -> &'static str {
    match channel {
        Some(Channel::Stable) => "stable",
        Some(Channel::Staging) => "staging",
        _ => "dev",
    }
}

pub fn report() -> serde_json::Value {
    serde_json::json!({
        "channel": channel().map(Channel::name),
        "version": VERSION,
        "bundle_type": bundle_type().map(|kind| format!("{kind:?}")),
    })
}

#[used]
static mut BUNDLE_TYPE: &str = "__TAURI_BUNDLE_TYPE_VAR_UNK";

const BUNDLE_TYPE_PREFIX: &str = "__TAURI_BUNDLE_TYPE_VAR_";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BundleType {
    Nsis,
    Msi,
}

pub fn bundle_type() -> Option<BundleType> {
    let marker = unsafe { std::ptr::read_volatile(&raw const BUNDLE_TYPE) };
    bundle_type_of(marker)
}

fn bundle_type_of(marker: &str) -> Option<BundleType> {
    match marker.strip_prefix(BUNDLE_TYPE_PREFIX) {
        Some("NSS") => Some(BundleType::Nsis),
        Some("MSI") => Some(BundleType::Msi),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_release_version_comes_from_the_build_environment() {
        assert_eq!(version(Some("1.5.0"), "0.1.0"), "1.5.0");
        assert_eq!(version(Some(""), "0.1.0"), "0.1.0");
        assert_eq!(version(None, "0.1.0"), "0.1.0");
    }

    #[test]
    fn the_bundlers_marker_is_in_the_binary_once_and_reads_as_its_package() {
        assert_eq!(bundle_type(), None);
        let marker = format!("{BUNDLE_TYPE_PREFIX}UNK");
        let binary = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let copies = regex::bytes::Regex::new(&regex::escape(&marker))
            .unwrap()
            .find_iter(&binary)
            .count();
        assert_eq!(copies, 1, "the bundler patches the first copy it finds");

        let patched = |kind: &str| bundle_type_of(&format!("{BUNDLE_TYPE_PREFIX}{kind}"));
        assert_eq!(patched("NSS"), Some(BundleType::Nsis));
        assert_eq!(patched("MSI"), Some(BundleType::Msi));
        assert_eq!(patched("UNK"), None);
    }
}
