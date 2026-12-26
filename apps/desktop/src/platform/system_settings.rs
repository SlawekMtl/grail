use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use desktop_runtime::{Result, ServiceError};
use grail_desktop_identity::Channel;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    LaunchAtLogin(bool),
    ShowTrayIcon(bool),
}

pub fn apply_effect(effect: Effect, cx: &gpui::App) -> Result<()> {
    match cx.try_global::<Installed>() {
        Some(adapter) => adapter.0.apply(effect),
        None => Ok(()),
    }
}

pub const KEYS: [&str; 2] = ["autostart", "show_tray_icon"];

pub fn effect(key: &str, value: &Value) -> Option<Effect> {
    let on = value.as_bool()?;
    match key {
        "autostart" => Some(Effect::LaunchAtLogin(on)),
        "show_tray_icon" => Some(Effect::ShowTrayIcon(on)),
        _ => None,
    }
}

pub trait SystemSettings: Send + Sync {
    fn apply(&self, effect: Effect) -> Result<()>;
}

#[derive(Clone)]
pub struct Installed(pub Arc<dyn SystemSettings>);

impl gpui::Global for Installed {}

pub fn apply(key: &str, value: &Value, cx: &gpui::App) -> Result<()> {
    match (effect(key, value), cx.try_global::<Installed>()) {
        (Some(effect), Some(adapter)) => adapter.0.apply(effect),
        _ => Ok(()),
    }
}

pub struct NativeSettings {
    pub login_item: LoginItem,
}

impl NativeSettings {
    pub fn for_profile(channel: Option<Channel>, profile: &Path) -> Result<Self> {
        Ok(Self {
            login_item: LoginItem::for_profile(channel, profile)?,
        })
    }
}

impl SystemSettings for NativeSettings {
    fn apply(&self, effect: Effect) -> Result<()> {
        match effect {
            Effect::LaunchAtLogin(on) => self.login_item.set(on),
            Effect::ShowTrayIcon(on) => {
                super::tray::set_visible(on);
                Ok(())
            }
        }
    }
}

pub struct LoginItem {
    pub name: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub channel: Option<Channel>,
    pub profile: Option<PathBuf>,
}

const LOGIN_ITEM_PREFIX: &str = "Grail Native Preview";

fn normalize_identity_path(path: &Path) -> PathBuf {
    let owned = strip_windows_verbatim_prefix(path);
    let absolute = if owned.is_absolute() {
        owned
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(owned)
    } else {
        owned
    };
    if let Ok(canonical) = std::fs::canonicalize(&absolute) {
        return strip_windows_verbatim_prefix(&canonical);
    }

    let mut cleaned = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                cleaned.pop();
            }
            other => cleaned.push(other.as_os_str()),
        }
    }

    let mut existing = cleaned.as_path();
    let mut tail = Vec::new();
    let canonical_base = loop {
        if let Ok(canonical) = std::fs::canonicalize(existing) {
            break canonical;
        }
        let Some(name) = existing.file_name() else {
            break existing.to_path_buf();
        };
        tail.push(name.to_os_string());
        match existing.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => existing = parent,
            _ => break PathBuf::new(),
        }
    };

    let mut result = canonical_base;
    for component in tail.into_iter().rev() {
        result.push(component);
    }
    let result = strip_windows_verbatim_prefix(&result);
    result
}

fn paths_match(a: &Path, b: &Path) -> bool {
    let a = normalize_identity_path(a);
    let b = normalize_identity_path(b);
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

fn default_sandbox_path() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join(".grail-gpui-sandbox"))
}

fn extract_profile_arg(args: &[String]) -> Option<PathBuf> {
    let mut profile = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--profile" {
            if let Some(dir) = iter.next() {
                profile = Some(PathBuf::from(dir));
            }
        } else if let Some(dir) = arg.strip_prefix("--profile=") {
            profile = Some(PathBuf::from(dir));
        }
    }
    profile
}

fn scoped_login_item_name(channel: Option<Channel>, profile: Option<&Path>) -> String {
    if let Some(channel) = channel {
        return format!("{LOGIN_ITEM_PREFIX} ({})", channel.name());
    }
    let Some(profile) = profile else {
        return LOGIN_ITEM_PREFIX.into();
    };
    let canonical = normalize_identity_path(profile);
    let digest = Sha256::digest(canonical.as_os_str().as_encoded_bytes());
    let suffix: String = digest
        .iter()
        .take(6)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{LOGIN_ITEM_PREFIX} ({suffix})")
}

impl LoginItem {
    pub fn for_profile(channel: Option<Channel>, profile: &Path) -> Result<Self> {
        Self::build(channel, Some(profile))
    }

    fn build(channel: Option<Channel>, profile: Option<&Path>) -> Result<Self> {
        let program = std::env::current_exe()
            .and_then(|path| path.canonicalize())
            .map_err(failure)?;
        let program = strip_windows_verbatim_prefix(&program);
        Ok(Self {
            name: scoped_login_item_name(channel, profile),
            program,
            args: std::env::args().skip(1).collect(),
            channel,
            profile: profile.map(Path::to_path_buf),
        })
    }

    fn legacy_command_matches(&self, legacy_program: &Path, legacy_args: &[String]) -> bool {
        if let Some(legacy_profile) = extract_profile_arg(legacy_args) {
            if self.channel.is_some() {
                return false;
            }
            let current_profile = self
                .profile
                .clone()
                .or_else(|| extract_profile_arg(&self.args));
            return current_profile.is_some_and(|current| paths_match(&legacy_profile, &current));
        }
        if !paths_match(legacy_program, &self.program) {
            return false;
        }
        if self.channel.is_some() {
            return true;
        }
        if let Some(explicit) = extract_profile_arg(&self.args) {
            return default_sandbox_path().is_some_and(|default| paths_match(&explicit, &default));
        }
        match (&self.profile, default_sandbox_path()) {
            (Some(profile), Some(default)) => paths_match(profile, &default),
            _ => true,
        }
    }

    pub fn set(&self, enabled: bool) -> Result<()> {
        windows_autostart::set(
            &self.name,
            &self.program,
            &self.args,
            enabled,
            |legacy_program, legacy_args| self.legacy_command_matches(legacy_program, legacy_args),
        )
    }
}

fn strip_windows_verbatim_prefix(path: &std::path::Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

fn windows_command(program: &std::path::Path, args: &[String]) -> String {
    let program = strip_windows_verbatim_prefix(program);
    let mut parts = Vec::with_capacity(1 + args.len());
    parts.push(windows_quote_always(&program.to_string_lossy()));
    for arg in args {
        parts.push(windows_quote_arg(arg));
    }
    parts.join(" ")
}

fn windows_quote_always(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in text.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else {
            if ch == '"' {
                for _ in 0..=backslashes {
                    out.push('\\');
                }
            }
            backslashes = 0;
        }
        out.push(ch);
    }
    for _ in 0..backslashes {
        out.push('\\');
    }
    out.push('"');
    out
}

fn windows_quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        arg.to_owned()
    } else {
        windows_quote_always(arg)
    }
}

fn parse_windows_command(cmdline: &str) -> Option<(PathBuf, Vec<String>)> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut in_quotes = false;
    let mut backslashes = 0usize;

    for ch in cmdline.chars() {
        match ch {
            '\\' => {
                in_token = true;
                backslashes += 1;
            }
            '"' => {
                in_token = true;
                for _ in 0..(backslashes / 2) {
                    current.push('\\');
                }
                if backslashes % 2 == 1 {
                    current.push('"');
                } else {
                    in_quotes = !in_quotes;
                }
                backslashes = 0;
            }
            ' ' | '\t' if !in_quotes => {
                for _ in 0..backslashes {
                    current.push('\\');
                }
                backslashes = 0;
                if in_token {
                    args.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            _ => {
                in_token = true;
                for _ in 0..backslashes {
                    current.push('\\');
                }
                backslashes = 0;
                current.push(ch);
            }
        }
    }
    for _ in 0..backslashes {
        current.push('\\');
    }
    if in_token {
        args.push(current);
    }
    let mut iter = args.into_iter();
    let program = PathBuf::from(iter.next()?);
    Some((program, iter.collect()))
}

mod windows_autostart {
    use std::path::Path;

    use super::{LOGIN_ITEM_PREFIX, Result, failure, parse_windows_command, windows_command};

    const RUN_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    const STARTUP_APPROVED_KEY: &str =
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    const STARTUP_ENABLED: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    pub(super) fn set(
        name: &str,
        program: &Path,
        args: &[String],
        enabled: bool,
        legacy_matches: impl Fn(&Path, &[String]) -> bool,
    ) -> Result<()> {
        if enabled {
            let key = windows_registry::CURRENT_USER
                .create(RUN_KEY)
                .map_err(failure)?;
            key.set_string(name, windows_command(program, args))
                .map_err(failure)?;
            if let Ok(approved) = windows_registry::CURRENT_USER
                .options()
                .read()
                .write()
                .open(STARTUP_APPROVED_KEY)
                && approved.get_type(name).is_ok()
            {
                let _ = approved.set_bytes(name, windows_registry::Type::Bytes, &STARTUP_ENABLED);
            }
            if name != LOGIN_ITEM_PREFIX {
                remove_matching_legacy(&key, &legacy_matches)?;
            }
            Ok(())
        } else {
            let Ok(key) = windows_registry::CURRENT_USER
                .options()
                .read()
                .write()
                .open(RUN_KEY)
            else {
                return Ok(());
            };
            if key.get_type(name).is_ok() {
                key.remove_value(name).map_err(failure)?;
            }
            if name != LOGIN_ITEM_PREFIX {
                remove_matching_legacy(&key, &legacy_matches)?;
            }
            Ok(())
        }
    }

    fn remove_matching_legacy(
        key: &windows_registry::Key,
        legacy_matches: &impl Fn(&Path, &[String]) -> bool,
    ) -> Result<()> {
        let Ok(cmdline) = key.get_string(LOGIN_ITEM_PREFIX) else {
            return Ok(());
        };
        if let Some((legacy_program, legacy_args)) = parse_windows_command(&cmdline)
            && legacy_matches(&legacy_program, &legacy_args)
        {
            key.remove_value(LOGIN_ITEM_PREFIX).map_err(failure)?;
        }
        Ok(())
    }
}

fn failure(error: impl ToString) -> ServiceError {
    ServiceError::Failed(error.to_string().into())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_boolean_toggles_have_side_effects() {
        assert_eq!(
            effect("autostart", &json!(true)),
            Some(Effect::LaunchAtLogin(true))
        );
        assert_eq!(
            effect("show_tray_icon", &json!(false)),
            Some(Effect::ShowTrayIcon(false))
        );
        assert_eq!(effect("use_24_hour_time", &json!(true)), None);
    }

    #[test]
    fn windows_login_item_command_quotes_paths_and_strips_verbatim_prefix() {
        let cmd = windows_command(
            Path::new(r"\\?\C:\Program Files\Grail\Grail.exe"),
            &["--profile".into(), r"C:\Users\Jane Doe\Grail\".into()],
        );
        assert_eq!(
            cmd,
            r#""C:\Program Files\Grail\Grail.exe" --profile "C:\Users\Jane Doe\Grail\\""#
        );
        assert_eq!(
            parse_windows_command(&cmd),
            Some((
                PathBuf::from(r"C:\Program Files\Grail\Grail.exe"),
                vec!["--profile".into(), r"C:\Users\Jane Doe\Grail\".into()],
            ))
        );
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"\\?\UNC\server\share\Grail.exe")),
            PathBuf::from(r"\\server\share\Grail.exe")
        );
    }

    #[test]
    fn login_item_name_scopes_distinct_profiles_and_channels() {
        let dir = tempfile::tempdir().unwrap();
        let profile_a = dir.path().join("profile-a");
        let profile_b = dir.path().join("profile-b");
        std::fs::create_dir_all(&profile_a).unwrap();
        std::fs::create_dir_all(&profile_b).unwrap();

        let name_a = scoped_login_item_name(None, Some(&profile_a));
        let name_a_alias = scoped_login_item_name(None, Some(&profile_a.join(".")));
        let name_b = scoped_login_item_name(None, Some(&profile_b));
        let name_stable = scoped_login_item_name(Some(Channel::Stable), Some(&profile_a));
        let name_staging = scoped_login_item_name(Some(Channel::Staging), Some(&profile_a));

        assert_eq!(name_a, name_a_alias);
        assert_ne!(name_a, name_b);
        assert_ne!(name_a, name_stable);
        assert_ne!(name_stable, name_staging);

        std::fs::remove_dir_all(&profile_a).unwrap();
        assert_eq!(scoped_login_item_name(None, Some(&profile_a)), name_a);
    }

    #[test]
    fn legacy_login_entry_cleanup_removes_matching_profile_without_touching_others() {
        let dir = tempfile::tempdir().unwrap();
        let profile_a = dir.path().join("sandbox-a");
        let profile_b = dir.path().join("sandbox-b");
        std::fs::create_dir_all(&profile_a).unwrap();
        std::fs::create_dir_all(&profile_b).unwrap();
        let program = PathBuf::from(r"C:\Users\me\AppData\Local\Grail\grail.exe");

        let legacy_a = LoginItem {
            name: LOGIN_ITEM_PREFIX.into(),
            program: program.clone(),
            args: vec!["--profile".into(), profile_a.to_string_lossy().into_owned()],
            channel: None,
            profile: Some(profile_a.clone()),
        };
        let item_a = LoginItem {
            name: scoped_login_item_name(None, Some(&profile_a)),
            program: program.clone(),
            args: vec!["--profile".into(), profile_a.to_string_lossy().into_owned()],
            channel: None,
            profile: Some(profile_a.clone()),
        };
        let item_b = LoginItem {
            name: scoped_login_item_name(None, Some(&profile_b)),
            program: program.clone(),
            args: vec!["--profile".into(), profile_b.to_string_lossy().into_owned()],
            channel: None,
            profile: Some(profile_b.clone()),
        };
        let item_stable = LoginItem {
            name: scoped_login_item_name(Some(Channel::Stable), None),
            program: program.clone(),
            args: Vec::new(),
            channel: Some(Channel::Stable),
            profile: None,
        };
        let item_staging = LoginItem {
            name: scoped_login_item_name(Some(Channel::Staging), None),
            program: PathBuf::from(r"C:\Users\me\AppData\Local\Grail Staging\grail-staging.exe"),
            args: Vec::new(),
            channel: Some(Channel::Staging),
            profile: None,
        };

        assert!(item_a.legacy_command_matches(&program, &legacy_a.args));
        assert!(!item_b.legacy_command_matches(&program, &legacy_a.args));
        assert!(!item_stable.legacy_command_matches(&program, &legacy_a.args));
        assert!(item_stable.legacy_command_matches(&program, &[]));
        assert!(!item_staging.legacy_command_matches(&program, &[]));
        assert!(!item_a.legacy_command_matches(&program, &[]));
    }
}
