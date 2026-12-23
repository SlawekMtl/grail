mod bgm;
pub mod demo;
mod view;

pub use view::{OnboardingPreview, OnboardingView, State};

pub const NEEDED_KEY: &str = "onboarding_needed";

pub fn needed(stored: Option<&serde_json::Value>) -> bool {
    stored.and_then(serde_json::Value::as_bool).unwrap_or(true)
}

pub async fn complete(
    runtime: &desktop_runtime::RuntimeHandle,
    shipping: Option<std::sync::Arc<grail_desktop_identity::store_json::StoreJson>>,
) -> desktop_runtime::Result<desktop_runtime::SessionId> {
    let welcome = crate::product::local::data::complete_onboarding(runtime).await?;
    if let Some(store) = shipping {
        use crate::shipping_store::{DESKTOP, ONBOARDING_NEEDED, write};
        runtime
            .service(move |_| write(store, DESKTOP, ONBOARDING_NEEDED, false.into()))?
            .receive()
            .await?;
    }
    Ok(welcome)
}

pub async fn import_shipping(
    runtime: &desktop_runtime::RuntimeHandle,
    store: std::sync::Arc<grail_desktop_identity::store_json::StoreJson>,
) -> desktop_runtime::Result<()> {
    use crate::shipping_store::{DESKTOP, ONBOARDING_NEEDED};
    runtime
        .submit(move |services| async move {
            let stored = crate::shipping_store::read(store, DESKTOP, ONBOARDING_NEEDED).await?;
            if needed(stored.as_ref()) {
                return Ok(());
            }
            services
                .executor
                .execute(
                    "INSERT INTO app_settings (id, value_json) VALUES (?1, 'false') ON CONFLICT(id) DO UPDATE SET value_json = excluded.value_json, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE app_settings.value_json IS NOT excluded.value_json".into(),
                    vec![serde_json::json!(NEEDED_KEY)],
                )
                .await
                .map(|_| ())
                .map_err(|error| desktop_runtime::ServiceError::Failed(error.to_string().into()))
        })?
        .receive()
        .await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Permissions,
    Calendar,
    Imports,
    Final,
}

pub fn steps(macos: bool) -> &'static [Step] {
    const MACOS: &[Step] = &[
        Step::Permissions,
        Step::Calendar,
        Step::Imports,
        Step::Final,
    ];
    if macos { MACOS } else { &MACOS[2..] }
}

pub fn next(steps: &[Step], step: Step) -> Option<Step> {
    let index = steps.iter().position(|candidate| *candidate == step)?;
    steps.get(index + 1).copied()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Completed,
    Active,
    Upcoming,
}

pub fn section(steps: &[Step], step: Step, current: Step) -> Option<Section> {
    let index = steps.iter().position(|candidate| *candidate == step)?;
    let current = steps.iter().position(|candidate| *candidate == current)?;
    Some(match index.cmp(&current) {
        std::cmp::Ordering::Less => Section::Completed,
        std::cmp::Ordering::Equal => Section::Active,
        std::cmp::Ordering::Greater => Section::Upcoming,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Access {
    #[default]
    NeverRequested,
    Denied,
    Authorized,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Permission {
    Microphone,
    SystemAudio,
    Accessibility,
    Calendar,
}

impl Permission {
    pub fn id(self) -> &'static str {
        match self {
            Self::Microphone => "microphone",
            Self::SystemAudio => "system_audio",
            Self::Accessibility => "accessibility",
            Self::Calendar => "calendar",
        }
    }

    fn access(self, detail: &str, requested: bool) -> Access {
        use crate::platform::permissions::NOT_REQUESTED;
        use crate::product::local::{PERMISSION_ALLOWED, PERMISSION_NOT_REQUIRED};

        match detail {
            PERMISSION_ALLOWED | PERMISSION_NOT_REQUIRED => Access::Authorized,
            _ if requested => Access::Denied,
            NOT_REQUESTED => Access::NeverRequested,
            _ if matches!(self, Self::Microphone | Self::SystemAudio) => Access::Denied,
            _ => Access::NeverRequested,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionAction {
    Request,
    OpenSettings,
}

pub fn permission_action(access: Access, macos: bool) -> PermissionAction {
    if macos && access == Access::Denied {
        PermissionAction::OpenSettings
    } else {
        PermissionAction::Request
    }
}

pub fn permissions_complete(
    microphone: Access,
    system_audio: Access,
    accessibility: Access,
) -> bool {
    [microphone, system_audio, accessibility]
        .iter()
        .all(|access| *access == Access::Authorized)
}

pub fn optional_completed_title(done: bool, title: &'static str) -> &'static str {
    if done { title } else { "Skipped" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_profiles_need_onboarding_until_it_is_finished() {
        assert!(needed(None));
        assert!(needed(Some(&serde_json::json!(true))));
        assert!(!needed(Some(&serde_json::json!(false))));
    }

    #[test]
    fn only_macos_asks_for_permissions_and_later_steps_stay_hidden() {
        assert_eq!(steps(true)[0], Step::Permissions);
        assert_eq!(steps(false)[0], Step::Imports);
        assert_eq!(
            section(steps(false), Step::Permissions, Step::Imports),
            None
        );
        assert_eq!(section(steps(false), Step::Calendar, Step::Imports), None);
        assert_eq!(next(steps(true), Step::Final), None);
        let steps = steps(true);
        assert_eq!(
            section(steps, Step::Permissions, Step::Calendar),
            Some(Section::Completed)
        );
        assert_eq!(
            section(steps, Step::Final, Step::Calendar),
            Some(Section::Upcoming)
        );
    }

    #[test]
    fn denied_macos_audio_opens_settings_but_first_requests_prompt() {
        use crate::platform::permissions::NOT_REQUESTED;
        for permission in [Permission::Microphone, Permission::SystemAudio] {
            assert_eq!(
                permission_action(permission.access(NOT_REQUESTED, false), true),
                PermissionAction::Request
            );
            assert_eq!(
                permission_action(permission.access("Denied in System Settings", false), true),
                PermissionAction::OpenSettings
            );
            assert_eq!(
                permission_action(permission.access(NOT_REQUESTED, true), true),
                PermissionAction::OpenSettings
            );
        }
        let ax = Permission::Accessibility;
        assert_eq!(
            permission_action(ax.access("Untrusted", false), true),
            PermissionAction::Request
        );
        assert_eq!(
            permission_action(ax.access("Untrusted", true), true),
            PermissionAction::OpenSettings
        );
        assert_eq!(
            permission_action(Access::Denied, false),
            PermissionAction::Request
        );
    }

    #[test]
    fn permissions_continue_only_when_every_grant_is_authorized() {
        use Access::*;
        assert!(permissions_complete(Authorized, Authorized, Authorized));
        assert!(!permissions_complete(Denied, Authorized, Authorized));
        assert!(!permissions_complete(Authorized, Denied, Authorized));
        assert!(!permissions_complete(Authorized, Authorized, Denied));
        assert!(!permissions_complete(
            Authorized,
            Authorized,
            NeverRequested
        ));
    }
}
