#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "windows")]
pub use windows::*;

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn list_installed_apps() -> Vec<InstalledApp> {
    Vec::new()
}

const SELF_BUNDLE_IDS: &[&str] = &[
    "com.grail.dev",
    "com.grail.stable",
    "com.grail.staging",
    "com.grail.nightly",
    "com.grail.dev",
    "com.grail.stable",
    "com.grail.staging",
    "com.grail.nightly",
];

const SELF_APP_NAMES: &[&str] = &[
    "grail",
    "grail dev",
    "grail staging",
    "grail nightly",
    "hyprnote",
    "hyprnote staging",
    "hyprnote nightly",
    "char",
    "char staging",
    "char nightly",
];

const SELF_APP_PATH_SEGMENTS: &[&str] = &[
    "/grail.app/",
    "/grail staging.app/",
    "/grail nightly.app/",
    "/hyprnote.app/",
    "/hyprnote staging.app/",
    "/hyprnote nightly.app/",
    "/char.app/",
    "/char staging.app/",
    "/char nightly.app/",
];

const ALSA_CLIENT_NAME_PREFIXES: &[&str] = &["pipewire alsa [", "alsa plug-in ["];

fn alsa_client_process_name(value: &str) -> Option<String> {
    ALSA_CLIENT_NAME_PREFIXES
        .iter()
        .find_map(|prefix| value.strip_prefix(prefix))
        .and_then(|rest| rest.strip_suffix(']'))
        .map(|process| process.replace('-', " "))
}

fn is_self_app(app: &InstalledApp) -> bool {
    let id = app.id.to_lowercase();
    let name = app.name.to_lowercase();

    SELF_BUNDLE_IDS.contains(&id.as_str())
        || SELF_APP_NAMES.contains(&name.as_str())
        || [id.as_str(), name.as_str()]
            .into_iter()
            .filter_map(alsa_client_process_name)
            .any(|process| SELF_APP_NAMES.contains(&process.as_str()))
        || SELF_APP_PATH_SEGMENTS
            .iter()
            .any(|segment| id.contains(segment))
}

pub fn mic_app_id(id: &str) -> &str {
    if id.eq_ignore_ascii_case("com.microsoft.teams2.modulehost") {
        crate::meeting_automation::NativeMeetingApp::Teams.bundle_id()
    } else {
        id
    }
}

pub fn list_mic_using_apps() -> Result<Vec<InstalledApp>, crate::Error> {
    let apps = {
        #[cfg(target_os = "macos")]
        {
            macos::list_mic_using_apps()?
        }
        #[cfg(target_os = "linux")]
        {
            linux::list_mic_using_apps()?
        }
        #[cfg(target_os = "windows")]
        {
            windows::list_mic_using_apps()?
        }

        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            Vec::<InstalledApp>::new()
        }
    };

    Ok(apps.into_iter().filter(|app| !is_self_app(app)).collect())
}

pub fn list_apps_holding_power_assertion(name: &str) -> Result<Vec<InstalledApp>, crate::Error> {
    #[cfg(target_os = "macos")]
    {
        macos::apps_holding_power_assertion(name)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = name;
        Ok(Vec::new())
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InstalledApp {
    pub id: String,
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str) -> InstalledApp {
        InstalledApp {
            id: id.to_string(),
            name: name.to_string(),
        }
    }

    #[test]
    fn is_self_app_matches_only_grail_identities() {
        for (id, name, expected) in [
            ("com.grail.stable", "Grail", true),
            ("com.grail.stable", "Grail", true),
            ("com.hyprnote.Hyprnote", "Hyprnote", true),
            ("pid:42", "Grail", true),
            ("pid:43", "Char Nightly", true),
            ("pid:44", "Hyprnote Staging", true),
            (
                "/Applications/Grail.app/Contents/MacOS/grail",
                "Unknown",
                true,
            ),
            (
                "/Applications/Hyprnote Nightly.app/Contents/MacOS/Hyprnote Nightly",
                "Unknown",
                true,
            ),
            ("PipeWire ALSA [grail]", "PipeWire ALSA [grail]", true),
            (
                "PipeWire ALSA [grail-nightly]",
                "PipeWire ALSA [grail-nightly]",
                true,
            ),
            ("ALSA plug-in [grail]", "ALSA plug-in [grail]", true),
            (
                "PipeWire ALSA [grail-dev]",
                "PipeWire ALSA [grail-dev]",
                true,
            ),
            ("PipeWire ALSA [teams]", "PipeWire ALSA [teams]", false),
            (
                "PipeWire ALSA [grail]x",
                "PipeWire ALSA [grail]x",
                false,
            ),
            ("PipeWire ALSA [charm]", "PipeWire ALSA [charm]", false),
            ("com.adobe.character-animator", "Character Animator", false),
            (
                "/Applications/Chart.app/Contents/MacOS/Chart",
                "Chart",
                false,
            ),
        ] {
            assert_eq!(
                is_self_app(&app(id, name)),
                expected,
                "is_self_app({id:?}, {name:?})"
            );
        }
    }
}
