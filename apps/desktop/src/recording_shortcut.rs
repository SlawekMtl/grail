use std::{cell::RefCell, rc::Rc, str::FromStr, sync::Arc};

use desktop_runtime::{Result, RuntimeHandle, ServiceError};
use global_hotkey::hotkey::{Code, HotKey};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, Global, SharedString, Subscription, Task,
};

use crate::{
    platform::shortcuts::{NativeShortcuts, Shortcut},
    product::settings,
};

pub const RECORD_SHORTCUT_ID: &str = "record";

fn failed(message: impl Into<String>) -> ServiceError {
    ServiceError::Failed(message.into().into())
}

fn error_message(error: &ServiceError) -> SharedString {
    match error {
        ServiceError::Failed(message) | ServiceError::Unsupported(message) => {
            message.to_string().into()
        }
        error => error.to_string().into(),
    }
}

fn parse_recording_hotkey(shortcut: &str) -> Result<HotKey> {
    let key = HotKey::from_str(shortcut)
        .map_err(|error| failed(format!("Invalid recording shortcut: {error}")))?;
    if key.mods.is_empty() {
        return Err(failed(
            "Choose a shortcut with Control, Alt, Shift, or Command.",
        ));
    }
    if key.key == Code::Escape {
        return Err(failed(
            "Escape cannot be used as a recording shortcut. Choose another key.",
        ));
    }
    Ok(key)
}

pub fn validate(shortcut: &str) -> Result<()> {
    parse_recording_hotkey(shortcut).map(drop)
}

pub fn hotkeys_conflict(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() || b.is_empty() {
        return false;
    }
    match (HotKey::from_str(a), HotKey::from_str(b)) {
        (Ok(first), Ok(second)) => first.id() == second.id(),
        _ => false,
    }
}

pub trait ShortcutBackend {
    fn replace(&mut self, bindings: &[Shortcut]) -> Result<()>;
}

impl ShortcutBackend for NativeShortcuts {
    fn replace(&mut self, bindings: &[Shortcut]) -> Result<()> {
        NativeShortcuts::replace(self, bindings)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordingConfigureOutcome {
    Disabled,
    Ready,
}

pub struct ShortcutHub<B> {
    backend: B,
    recording_shortcut: Option<String>,
    recording_suspended: bool,
}

impl<B: ShortcutBackend> ShortcutHub<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            recording_shortcut: None,
            recording_suspended: false,
        }
    }

    pub fn desired_bindings(&self) -> Vec<Shortcut> {
        let mut all = Vec::new();
        if !self.recording_suspended
            && let Some(record) = self.recording_shortcut.as_deref()
        {
            all.push(Shortcut {
                id: RECORD_SHORTCUT_ID.into(),
                accelerator: record.into(),
                active_during_capture_only: false,
            });
        }
        all
    }

    pub fn configure_recording(
        &mut self,
        shortcut: Option<&str>,
    ) -> Result<RecordingConfigureOutcome> {
        let shortcut = shortcut.map(str::trim).filter(|value| !value.is_empty());
        self.recording_shortcut = None;
        self.backend.replace(&self.desired_bindings())?;
        let Some(shortcut) = shortcut else {
            return Ok(RecordingConfigureOutcome::Disabled);
        };
        validate(shortcut)?;
        self.recording_shortcut = Some(shortcut.to_owned());
        if self.recording_suspended {
            return Ok(RecordingConfigureOutcome::Ready);
        }
        if let Err(error) = self.backend.replace(&self.desired_bindings()) {
            self.recording_shortcut = None;
            return Err(failed(format!(
                "Could not register recording shortcut. It may be used by another app: {error}"
            )));
        }
        Ok(RecordingConfigureOutcome::Ready)
    }

    pub fn set_recording_suspended(&mut self, suspended: bool) -> Result<()> {
        if self.recording_suspended == suspended {
            return Ok(());
        }
        self.recording_suspended = suspended;
        if suspended {
            return self.backend.replace(&self.desired_bindings());
        }
        if self.recording_shortcut.is_none() {
            return Ok(());
        }
        self.backend
            .replace(&self.desired_bindings())
            .map_err(|error| {
                self.recording_shortcut = None;
                failed(format!(
                    "Could not register recording shortcut. It may be used by another app: {error}"
                ))
            })
    }
}

pub struct RecordingHotkeys {
    pub hub: Rc<RefCell<ShortcutHub<NativeShortcuts>>>,
}

impl Global for RecordingHotkeys {}

pub trait RecordingShortcuts {
    fn configure(&mut self, shortcut: Option<&str>) -> Result<RecordingConfigureOutcome>;
    fn set_suspended(&mut self, suspended: bool) -> Result<()>;
}

pub struct RecordingPort<B> {
    hub: Rc<RefCell<ShortcutHub<B>>>,
}

impl<B> RecordingPort<B> {
    pub fn new(hub: Rc<RefCell<ShortcutHub<B>>>) -> Self {
        Self { hub }
    }
}

impl<B: ShortcutBackend> RecordingShortcuts for RecordingPort<B> {
    fn configure(&mut self, shortcut: Option<&str>) -> Result<RecordingConfigureOutcome> {
        self.hub.borrow_mut().configure_recording(shortcut)
    }

    fn set_suspended(&mut self, suspended: bool) -> Result<()> {
        self.hub.borrow_mut().set_recording_suspended(suspended)
    }
}

struct UnavailableRecordingShortcuts;

impl RecordingShortcuts for UnavailableRecordingShortcuts {
    fn configure(&mut self, shortcut: Option<&str>) -> Result<RecordingConfigureOutcome> {
        match shortcut.map(str::trim).filter(|s| !s.is_empty()) {
            None => Ok(RecordingConfigureOutcome::Disabled),
            Some(_) => Err(failed(
                "Global shortcuts are unavailable in this desktop session.",
            )),
        }
    }

    fn set_suspended(&mut self, _: bool) -> Result<()> {
        Ok(())
    }
}

#[derive(Default)]
pub struct RecordingShortcutStatus {
    pub ready: bool,
    pub error: Option<SharedString>,
    pub capturing_shortcut: bool,
}

pub enum RecordingStatusRequest {
    Retry,
}

impl EventEmitter<RecordingStatusRequest> for RecordingShortcutStatus {}

struct StatusGlobal(Entity<RecordingShortcutStatus>);
impl Global for StatusGlobal {}

impl RecordingShortcutStatus {
    pub fn global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<StatusGlobal>()
            .map(|global| global.0.clone())
    }

    pub fn install(cx: &mut App) -> Entity<Self> {
        let status = cx.new(|_| Self::default());
        cx.set_global(StatusGlobal(status.clone()));
        status
    }

    pub fn set_capturing_shortcut(&mut self, capturing: bool, cx: &mut Context<Self>) {
        if self.capturing_shortcut != capturing {
            self.capturing_shortcut = capturing;
            cx.notify();
        }
    }

    pub fn retry(&mut self, cx: &mut Context<Self>) {
        cx.emit(RecordingStatusRequest::Retry);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Configured {
    shortcut: String,
    retry: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BindingState {
    None,
    Confirmed,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Suspension {
    Active,
    Suspended,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ArmingState {
    Disarmed,
    Configured {
        config: Configured,
        binding: BindingState,
        suspension: Suspension,
    },
}

pub struct RecordingShortcut {
    shortcuts: Box<dyn RecordingShortcuts>,
    status: Entity<RecordingShortcutStatus>,
    preferences: Option<Arc<settings::Snapshot>>,
    arming: ArmingState,
    retry: u64,
    _subscriptions: Vec<Subscription>,
    _tasks: Vec<Task<()>>,
}

impl RecordingShortcut {
    pub fn install(runtime: RuntimeHandle, cx: &mut App) -> Entity<Self> {
        let shortcuts: Box<dyn RecordingShortcuts> = match cx.has_global::<RecordingHotkeys>() {
            true => Box::new(RecordingPort::new(
                cx.remove_global::<RecordingHotkeys>().hub,
            )),
            false => Box::new(UnavailableRecordingShortcuts),
        };
        let status = RecordingShortcutStatus::install(cx);
        cx.new(|cx| Self::new(runtime, shortcuts, status, cx))
    }

    pub fn new(
        runtime: RuntimeHandle,
        shortcuts: Box<dyn RecordingShortcuts>,
        status: Entity<RecordingShortcutStatus>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&status, |this, _, cx| this.sync(cx)),
            cx.subscribe(&status, |this, _, request, cx| match request {
                RecordingStatusRequest::Retry => {
                    this.retry += 1;
                    this.sync(cx);
                }
            }),
        ];
        Self {
            shortcuts,
            status,
            preferences: None,
            arming: ArmingState::Disarmed,
            retry: 0,
            _subscriptions: subscriptions,
            _tasks: vec![Self::watch_preferences(runtime, cx)],
        }
    }

    fn watch_preferences(runtime: RuntimeHandle, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            if !crate::runtime_bridge::ready(&runtime).await {
                return;
            }
            let Ok(mut watch) = async { settings::watch(&runtime)?.receive().await }.await else {
                return;
            };
            loop {
                if watch
                    .terminal_error()
                    .or_else(|| watch.errors.try_recv().ok())
                    .is_some()
                {
                    break;
                }
                let rows = watch.snapshots.borrow_and_update().rows.clone();
                let snapshot = settings::decode(&rows).ok().map(Arc::new);
                if this
                    .update(cx, |this, cx| {
                        this.preferences = snapshot;
                        this.sync(cx);
                    })
                    .is_err()
                    || watch.snapshots.changed().await.is_err()
                {
                    break;
                }
            }
            let _ = watch.unsubscribe().await;
        })
    }

    fn text(&self, key: &str) -> String {
        self.preferences
            .as_ref()
            .and_then(|preferences| preferences.get(key))
            .and_then(|setting| setting.value.as_str())
            .unwrap_or_default()
            .to_owned()
    }

    fn update_status(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut RecordingShortcutStatus)) {
        let recovered = self.status.update(cx, |status, cx| {
            let failing = status.error.is_some();
            f(status);
            cx.notify();
            failing && status.error.is_none()
        });
        if recovered {
            crate::shortcut_failures::recovered(cx);
        }
    }

    fn report_failure(&self, cx: &mut Context<Self>) {
        if let Some(message) = self.status.read(cx).error.clone() {
            crate::shortcut_failures::failed(message, cx);
        }
    }

    fn set_binding(&mut self, next: BindingState) {
        if let ArmingState::Configured { binding, .. } = &mut self.arming {
            *binding = next;
        }
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        if self.preferences.is_none() {
            return;
        }
        let raw = self.text("recording_shortcut");
        let desired_shortcut = raw.trim();
        let capturing = self.status.read(cx).capturing_shortcut;

        if desired_shortcut.is_empty() {
            self.disarm(cx);
            return;
        }

        let desired = Configured {
            shortcut: desired_shortcut.to_owned(),
            retry: self.retry,
        };
        if capturing {
            if matches!(self.arming, ArmingState::Configured { .. }) {
                self.set_suspended(true, cx);
            }
            return;
        }
        if let ArmingState::Configured {
            config,
            binding,
            suspension,
        } = &self.arming
        {
            let retry_failed_on_resume =
                *suspension == Suspension::Suspended && *binding != BindingState::Confirmed;
            if *config == desired && !retry_failed_on_resume {
                if *suspension == Suspension::Suspended {
                    self.set_suspended(false, cx);
                }
                return;
            }
        }

        let _ = self.shortcuts.set_suspended(false);
        self.arming = ArmingState::Configured {
            config: desired.clone(),
            binding: BindingState::None,
            suspension: Suspension::Active,
        };
        self.apply_configure(&desired.shortcut, cx);
    }

    fn apply_configure(&mut self, shortcut: &str, cx: &mut Context<Self>) {
        match self.shortcuts.configure(Some(shortcut)) {
            Ok(RecordingConfigureOutcome::Disabled) => {
                self.arming = ArmingState::Disarmed;
                self.update_status(cx, |status| {
                    status.ready = false;
                    status.error = None;
                });
            }
            Ok(RecordingConfigureOutcome::Ready) => {
                self.set_binding(BindingState::Confirmed);
                self.update_status(cx, |status| {
                    status.ready = true;
                    status.error = None;
                });
            }
            Err(error) => {
                self.set_binding(BindingState::Failed);
                let message = error_message(&error);
                self.update_status(cx, |status| {
                    status.ready = false;
                    status.error = Some(message);
                });
                self.report_failure(cx);
            }
        }
    }

    fn set_suspended(&mut self, suspended: bool, cx: &mut Context<Self>) {
        let target = if suspended {
            Suspension::Suspended
        } else {
            Suspension::Active
        };
        let Some(confirmed) = (match &mut self.arming {
            ArmingState::Configured {
                binding,
                suspension,
                ..
            } => {
                if *suspension == target {
                    return;
                }
                *suspension = target;
                Some(*binding == BindingState::Confirmed)
            }
            ArmingState::Disarmed => None,
        }) else {
            return;
        };
        if suspended {
            self.update_status(cx, |status| status.ready = false);
            if let Err(error) = self.shortcuts.set_suspended(true) {
                tracing::warn!(%error, "recording shortcut pause failed");
            }
        } else {
            match self.shortcuts.set_suspended(false) {
                Ok(()) => {
                    self.update_status(cx, |status| {
                        status.ready = confirmed;
                        if confirmed {
                            status.error = None;
                        }
                    });
                }
                Err(error) => {
                    self.set_binding(BindingState::Failed);
                    let message = error_message(&error);
                    self.update_status(cx, |status| {
                        status.ready = false;
                        status.error = Some(message);
                    });
                    self.report_failure(cx);
                }
            }
        }
    }

    fn disarm(&mut self, cx: &mut Context<Self>) {
        if matches!(self.arming, ArmingState::Disarmed) {
            return;
        }
        self.arming = ArmingState::Disarmed;
        self.update_status(cx, |status| {
            status.ready = false;
            status.error = None;
        });
        if let Err(error) = self
            .shortcuts
            .set_suspended(false)
            .and_then(|()| self.shortcuts.configure(None).map(drop))
        {
            tracing::warn!(%error, "recording shortcut release failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::Mutex, time::Duration};

    use desktop_runtime::Profile;
    use gpui::TestAppContext;

    use super::*;
    use crate::test_support::wait_until;

    type RecordedBindings = Vec<(String, String)>;

    #[derive(Clone, Default)]
    struct FakeBackend {
        calls: Arc<Mutex<Vec<RecordedBindings>>>,
        fail_accelerator: Arc<Mutex<Option<String>>>,
    }

    impl FakeBackend {
        fn last(&self) -> Option<RecordedBindings> {
            self.calls.lock().unwrap().last().cloned()
        }
    }

    impl ShortcutBackend for FakeBackend {
        fn replace(&mut self, bindings: &[Shortcut]) -> Result<()> {
            let pairs: Vec<(String, String)> = bindings
                .iter()
                .map(|b| (b.id.to_string(), b.accelerator.to_string()))
                .collect();
            if let Some(fail) = self.fail_accelerator.lock().unwrap().as_deref()
                && pairs.iter().any(|(_, acc)| acc == fail)
            {
                return Err(failed("already registered by another app"));
            }
            self.calls.lock().unwrap().push(pairs);
            Ok(())
        }
    }

    #[test]
    fn shortcut_hub_registers_rebinds_and_clears_recording_shortcut() {
        for invalid in ["", "KeyR", "Escape", "Control+Escape", "Fn", "not-a-key"] {
            assert!(validate(invalid).is_err(), "expected invalid: {invalid}");
        }
        assert!(validate("Control+Alt+KeyR").is_ok());
        assert!(validate("CommandOrControl+Shift+KeyR").is_ok());
        let platform_equiv = "Control+Shift+KeyR";
        assert!(hotkeys_conflict(
            "CommandOrControl+Shift+KeyR",
            platform_equiv
        ));
        assert!(!hotkeys_conflict("Control+Alt+KeyR", ""));

        let backend = FakeBackend::default();
        let mut hub = ShortcutHub::new(backend.clone());

        assert!(hub.desired_bindings().is_empty());

        assert_eq!(
            hub.configure_recording(Some("Control+Alt+KeyR")).unwrap(),
            RecordingConfigureOutcome::Ready
        );
        assert_eq!(
            backend.last().unwrap(),
            vec![("record".into(), "Control+Alt+KeyR".into())]
        );

        hub.configure_recording(Some("Shift+Super+KeyM")).unwrap();
        assert_eq!(
            backend.last().unwrap(),
            vec![("record".into(), "Shift+Super+KeyM".into())]
        );

        hub.set_recording_suspended(true).unwrap();
        assert_eq!(backend.last().unwrap(), Vec::<(String, String)>::new());
        hub.set_recording_suspended(false).unwrap();
        assert_eq!(
            backend.last().unwrap(),
            vec![("record".into(), "Shift+Super+KeyM".into())]
        );

        *backend.fail_accelerator.lock().unwrap() = Some("Control+Alt+KeyX".into());
        assert!(hub.configure_recording(Some("Control+Alt+KeyX")).is_err());
        assert!(
            hub.desired_bindings()
                .iter()
                .all(|b| b.id.as_ref() != "record")
        );

        *backend.fail_accelerator.lock().unwrap() = None;
        hub.configure_recording(Some("Control+Alt+KeyR")).unwrap();
        assert_eq!(
            hub.configure_recording(None).unwrap(),
            RecordingConfigureOutcome::Disabled
        );
        assert_eq!(backend.last().unwrap(), Vec::<(String, String)>::new());
    }

    #[gpui::test]
    fn recording_shortcut_persists_round_trip_and_syncs_rebind_and_clear_live(
        cx: &mut TestAppContext,
    ) {
        cx.executor().allow_parking();
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("library.sqlite");
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: db_path.clone(),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();

        let save_recording_shortcut = |runtime: &RuntimeHandle, value: &str| {
            futures::executor::block_on(async {
                let watch = settings::watch(runtime).unwrap().receive().await.unwrap();
                let snapshot = settings::decode(&watch.snapshots.borrow().rows).unwrap();
                let _ = watch.unsubscribe().await;
                settings::save(
                    runtime,
                    "recording_shortcut".into(),
                    snapshot["recording_shortcut"].clone(),
                    serde_json::json!(value),
                )
                .unwrap()
                .receive()
                .await
                .unwrap();
            });
        };

        let backend = FakeBackend::default();
        let hub = Rc::new(RefCell::new(ShortcutHub::new(backend.clone())));
        let status = cx.update(RecordingShortcutStatus::install);
        let controller = cx.new(|cx| {
            RecordingShortcut::new(
                runtime.clone(),
                Box::new(RecordingPort::new(hub)),
                status.clone(),
                cx,
            )
        });
        wait_until(cx.executor(), "the shortcut preferences load", || {
            controller.read_with(cx, |ctrl, _| ctrl.preferences.is_some())
        });

        assert_eq!(backend.last(), None);
        assert!(!status.read_with(cx, |status, _| status.ready));

        save_recording_shortcut(&runtime, "Control+Alt+KeyR");
        wait_until(cx.executor(), "Control+Alt+KeyR registered", || {
            backend.last().as_deref()
                == Some(&[("record".to_owned(), "Control+Alt+KeyR".to_owned())])
        });
        assert!(status.read_with(cx, |status, _| status.ready && status.error.is_none()));

        save_recording_shortcut(&runtime, "");
        wait_until(cx.executor(), "the record shortcut unregistered", || {
            backend.last().as_deref() == Some(&[])
        });
        assert!(!status.read_with(cx, |status, _| status.ready));

        save_recording_shortcut(&runtime, "Shift+Super+KeyM");
        wait_until(cx.executor(), "Shift+Super+KeyM registered", || {
            backend.last().as_deref()
                == Some(&[("record".to_owned(), "Shift+Super+KeyM".to_owned())])
        });
        drop(controller);
        futures::executor::block_on(runtime.shutdown()).unwrap();

        let (reopened_runtime, reopened_ready) =
            RuntimeHandle::start(Profile { database: db_path }).unwrap();
        futures::executor::block_on(reopened_ready.receive()).unwrap();
        let reopened_backend = FakeBackend::default();
        let reopened_hub = Rc::new(RefCell::new(ShortcutHub::new(reopened_backend.clone())));
        let reopened_status = cx.update(RecordingShortcutStatus::install);
        let reopened_controller = cx.new(|cx| {
            RecordingShortcut::new(
                reopened_runtime.clone(),
                Box::new(RecordingPort::new(reopened_hub)),
                reopened_status.clone(),
                cx,
            )
        });
        wait_until(cx.executor(), "Shift+Super+KeyM reopened", || {
            reopened_backend.last().as_deref()
                == Some(&[("record".to_owned(), "Shift+Super+KeyM".to_owned())])
        });
        assert!(reopened_status.read_with(cx, |status, _| status.ready));

        drop(reopened_controller);
        futures::executor::block_on(reopened_runtime.shutdown()).unwrap();
    }

    #[gpui::test]
    fn recording_shortcut_waits_for_runtime_ready_before_subscribing_to_settings(
        cx: &mut TestAppContext,
    ) {
        cx.executor().allow_parking();
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("library.sqlite");

        let save_recording_shortcut = |runtime: &RuntimeHandle, value: &str| {
            futures::executor::block_on(async {
                let watch = settings::watch(runtime).unwrap().receive().await.unwrap();
                let snapshot = settings::decode(&watch.snapshots.borrow().rows).unwrap();
                let _ = watch.unsubscribe().await;
                settings::save(
                    runtime,
                    "recording_shortcut".into(),
                    snapshot["recording_shortcut"].clone(),
                    serde_json::json!(value),
                )
                .unwrap()
                .receive()
                .await
                .unwrap();
            });
        };

        let (seed_runtime, seed_ready) = RuntimeHandle::start(Profile {
            database: db_path.clone(),
        })
        .unwrap();
        futures::executor::block_on(seed_ready.receive()).unwrap();
        save_recording_shortcut(&seed_runtime, "Control+Alt+KeyR");
        futures::executor::block_on(seed_runtime.shutdown()).unwrap();

        let held =
            std::fs::File::create(directory.path().join("com.grail.staging.running.lock")).unwrap();
        held.try_lock().unwrap();
        let (runtime, _ready) = RuntimeHandle::start_with(
            Profile { database: db_path },
            desktop_runtime::Startup {
                lock_wait: Duration::from_secs(30),
                ..desktop_runtime::Startup::shipping(
                    directory.path().to_path_buf(),
                    "com.grail.staging",
                )
            },
        )
        .unwrap();
        let mut startup = runtime.startup();
        wait_until(cx.executor(), "the runtime wait for its lock", || {
            *startup.borrow_and_update() == desktop_runtime::StartupStatus::WaitingForLock
        });
        assert_eq!(
            *startup.borrow(),
            desktop_runtime::StartupStatus::WaitingForLock
        );
        assert!(matches!(
            *runtime.state().borrow(),
            desktop_runtime::RuntimeState::Starting
        ));

        let backend = FakeBackend::default();
        let hub = Rc::new(RefCell::new(ShortcutHub::new(backend.clone())));
        let status = cx.update(RecordingShortcutStatus::install);
        let controller = cx.new(|cx| {
            RecordingShortcut::new(
                runtime.clone(),
                Box::new(RecordingPort::new(hub)),
                status.clone(),
                cx,
            )
        });
        cx.run_until_parked();
        assert_eq!(backend.last(), None);
        assert!(!status.read_with(cx, |status, _| status.ready));

        drop(held);
        wait_until(
            cx.executor(),
            "Control+Alt+KeyR registered once the runtime is ready",
            || {
                backend.last().as_deref()
                    == Some(&[("record".to_owned(), "Control+Alt+KeyR".to_owned())])
            },
        );
        assert!(status.read_with(cx, |status, _| status.ready && status.error.is_none()));

        save_recording_shortcut(&runtime, "Shift+Super+KeyM");
        wait_until(cx.executor(), "Shift+Super+KeyM registered", || {
            backend.last().as_deref()
                == Some(&[("record".to_owned(), "Shift+Super+KeyM".to_owned())])
        });
        assert!(status.read_with(cx, |status, _| status.ready && status.error.is_none()));

        drop(controller);
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }
}
