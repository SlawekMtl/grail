use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::Arc,
};

use desktop_runtime::{CancellationToken, RuntimeHandle, ServiceError};
use futures::future::{Either, select};
use gpui::{
    AnyElement, Context, Entity, EventEmitter, Focusable, KeyDownEvent, Render, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use serde_json::Value;

use crate::ui::{
    input::{InputEvent, TextInput},
    theme::{Theme, theme},
};

use super::{
    controls,
    settings::{self, Setting, Snapshot},
};
use crate::ui::a11y::Accessible;

pub(crate) const GENERAL_SETTINGS_KEYS: &[&str] = &[
    "autostart",
    "automatic_updates",
    "restart_for_updates",
    "floating_bar_enabled",
    "show_app_in_dock",
    "show_tray_icon",
];

type OnSelect = Rc<dyn Fn(&mut PreferencesView, String, &mut Context<PreferencesView>)>;

pub struct SelectOption {
    pub value: SharedString,
    pub label: SharedString,
    pub detail: Option<SharedString>,
    pub locale: &'static str,
}

impl SelectOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            detail: None,
            locale: crate::i18n::SOURCE_LOCALE,
        }
    }

    pub fn localized(value: impl Into<SharedString>, label: crate::i18n::LocalizedText) -> Self {
        Self {
            value: value.into(),
            label: label.text.into(),
            detail: None,
            locale: label.locale,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ShortcutCapture {
    Recording,
}

pub struct PreferencesView {
    pub(super) runtime: RuntimeHandle,
    pub(super) storage_locations: Option<super::services::StorageLocations>,
    pub section: &'static str,
    snapshot: Option<Arc<Snapshot>>,
    desired: BTreeMap<String, Value>,
    saving: BTreeSet<String>,
    confirmed: BTreeMap<String, Setting>,
    pub(super) menu: Option<&'static str>,
    pub(super) menu_search: Entity<TextInput>,
    pub(super) dictionary_input: Entity<TextInput>,
    pub(super) spoken_input: Entity<TextInput>,
    pub(super) spoken_index: Option<usize>,
    cancellation: CancellationToken,
    status: Option<String>,
    active: bool,
    pub(super) lock_available: bool,
    pub(super) authenticating: bool,
    pub(super) microphones: Vec<String>,
    pub(super) shortcut_capture: Option<ShortcutCapture>,
    pub(super) recording_shortcut_focus: gpui::FocusHandle,
    pub(super) recorder_focus: [gpui::FocusHandle; 2],
    pub(super) shortcut_query: String,
    advanced: BTreeSet<&'static str>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ServiceError> for PreferencesView {}
impl EventEmitter<super::OpenSettingsPage> for PreferencesView {}
impl EventEmitter<super::RestartToUpdate> for PreferencesView {}

impl PreferencesView {
    pub fn new(
        runtime: RuntimeHandle,
        storage_locations: Option<super::services::StorageLocations>,
        cx: &mut Context<Self>,
    ) -> Self {
        let menu_search = cx.new(|cx| TextInput::new(crate::i18n::t("Search...", cx), cx).inline());
        let subscription = cx.subscribe(&menu_search, |_, _, _: &InputEvent, cx| cx.notify());
        let dictionary_input = cx.new(|cx| {
            TextInput::new(
                crate::i18n::t("Add names, jargon, or product terms to prefer", cx),
                cx,
            )
            .inline()
        });
        let dictionary_subscription =
            cx.subscribe(&dictionary_input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Submitted) {
                    this.add_dictionary_terms(cx);
                }
            });
        let spoken_input = cx.new(|cx| TextInput::new("", cx).inline());
        let spoken_subscription = cx.subscribe(&spoken_input, |this, _, event, cx| match event {
            InputEvent::Submitted => this.add_spoken_language(cx),
            _ => {
                this.spoken_index = None;
                cx.notify();
            }
        });
        let locale_subscription = cx.observe_global::<crate::i18n::LocaleState>(|this, cx| {
            let search_placeholder = crate::i18n::t("Search...", cx);
            this.menu_search
                .update(cx, |input, _| input.set_placeholder(search_placeholder));
            let dictionary_placeholder =
                crate::i18n::t("Add names, jargon, or product terms to prefer", cx);
            this.dictionary_input
                .update(cx, |input, _| input.set_placeholder(dictionary_placeholder));
            cx.notify();
        });
        let mut subscriptions = vec![
            subscription,
            dictionary_subscription,
            spoken_subscription,
            locale_subscription,
            cx.observe_global::<crate::contracts::ReadyUpdate>(|_, cx| cx.notify()),
        ];
        if let Some(status) = crate::recording_shortcut::RecordingShortcutStatus::global(cx) {
            subscriptions.push(cx.observe(&status, |_, _, cx| cx.notify()));
        }
        cx.on_release(|this: &mut Self, cx| {
            if this.shortcut_capture.is_some() {
                this.set_shortcut_capture(None, cx);
            }
        })
        .detach();
        let mut this = Self {
            runtime,
            storage_locations,
            section: "app",
            advanced: BTreeSet::new(),
            snapshot: None,
            desired: BTreeMap::new(),
            saving: BTreeSet::new(),
            confirmed: BTreeMap::new(),
            menu: None,
            menu_search,
            dictionary_input,
            spoken_input,
            spoken_index: None,
            cancellation: CancellationToken::new(),
            status: None,
            active: true,
            lock_available: false,
            authenticating: false,
            microphones: Vec::new(),
            shortcut_capture: None,
            recording_shortcut_focus: cx.focus_handle(),
            recorder_focus: [cx.focus_handle(), cx.focus_handle()],
            shortcut_query: String::new(),
            _subscriptions: subscriptions,
        };
        this.watch(cx);
        this
    }

    fn watch(&mut self, cx: &mut Context<Self>) {
        self.cancellation.cancel();
        self.cancellation = CancellationToken::new();
        let cancel = self.cancellation.clone();
        let reply = settings::watch(&self.runtime);
        cx.spawn(async move |this, cx| {
            let result = match reply {
                Ok(reply) => reply.receive().await,
                Err(error) => Err(error),
            };
            let mut watch = match result {
                Ok(watch) => watch,
                Err(error) => {
                    if !cancel.is_cancelled() {
                        let _ = this.update(cx, |this, cx| this.fail(error, cx));
                    }
                    return;
                }
            };
            loop {
                if cancel.is_cancelled() {
                    break;
                }
                let error = watch
                    .terminal_error()
                    .or_else(|| watch.errors.try_recv().ok());
                if let Some(error) = error {
                    let _ = this.update(cx, |this, cx| this.fail(error, cx));
                    break;
                }
                let rows = watch.snapshots.borrow_and_update().rows.clone();
                if this.update(cx, |this, _| this.confirmed.clear()).is_err() {
                    break;
                }
                let decoded = cx
                    .background_executor()
                    .spawn(async move { settings::decode(&rows).map(Arc::new) })
                    .await;
                if cancel.is_cancelled() {
                    break;
                }
                if this
                    .update(cx, |this, cx| match decoded {
                        Ok(mut snapshot) => {
                            for (key, setting) in std::mem::take(&mut this.confirmed) {
                                Arc::make_mut(&mut snapshot).insert(key, setting);
                            }
                            this.status = None;
                            this.snapshot = Some(snapshot);
                            cx.notify();
                        }
                        Err(error) => this.fail(error, cx),
                    })
                    .is_err()
                {
                    break;
                }
                match select(
                    Box::pin(cancel.cancelled()),
                    Box::pin(watch.snapshots.changed()),
                )
                .await
                {
                    Either::Left(_) | Either::Right((Err(_), _)) => break,
                    Either::Right((Ok(()), _)) => {}
                }
            }
            let _ = watch.unsubscribe().await;
        })
        .detach();
    }

    fn fail(&mut self, error: ServiceError, cx: &mut Context<Self>) {
        self.status = Some(error.to_string());
        cx.emit(error);
        cx.notify();
    }

    #[cfg(test)]
    pub fn loaded(&self) -> bool {
        self.snapshot.is_some()
    }

    pub fn value(&self, key: &str) -> Value {
        self.desired
            .get(key)
            .cloned()
            .or_else(|| {
                self.snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.get(key))
                    .map(|setting| setting.value.clone())
            })
            .or_else(|| {
                settings::definition(key)
                    .ok()
                    .map(|def| def.default.clone())
            })
            .unwrap_or(Value::Null)
    }

    pub fn flag(&self, key: &str) -> bool {
        self.value(key) == Value::Bool(true)
    }

    pub fn text(&self, key: &str) -> String {
        self.value(key).as_str().unwrap_or_default().to_owned()
    }

    pub fn writable(&self, key: &str) -> bool {
        settings::write_gate(key).is_none()
            && self.snapshot.as_ref().is_some_and(|snapshot| {
                snapshot
                    .get(key)
                    .is_none_or(|setting| setting.source != "Managed")
            })
    }

    pub fn managed(&self, key: &str) -> bool {
        self.snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.get(key))
            .is_some_and(|setting| setting.source == "Managed")
    }

    pub(super) fn lock_note(
        &self,
        key: &str,
        cx: &gpui::App,
    ) -> Option<crate::i18n::LocalizedText> {
        self.managed(key)
            .then(|| crate::i18n::t_resolved("Set by your IT administrator", cx))
    }

    pub(super) fn lock_banner(
        &self,
        keys: &[&str],
        colors: &Theme,
        cx: &gpui::App,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        keys.iter().any(|key| self.managed(key)).then(|| {
            let text = crate::i18n::t_resolved(
                "Some settings on this page are set by your IT administrator.",
                cx,
            );
            controls::lock_banner(text.text, colors).a11y_language(text.locale)
        })
    }

    pub fn set(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        if let Some(reason) = settings::write_gate(key) {
            cx.emit(ServiceError::Unsupported(reason.into()));
            return;
        }
        self.desired.insert(key.to_owned(), value);
        self.flush(key.to_owned(), cx);
        cx.notify();
    }

    fn flush(&mut self, key: String, cx: &mut Context<Self>) {
        if self.saving.contains(&key) {
            return;
        }
        let (Some(value), Some(base)) = (
            self.desired.get(&key).cloned(),
            self.snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.get(&key))
                .cloned(),
        ) else {
            return;
        };
        if base.value == value {
            self.desired.remove(&key);
            return;
        }
        let previous_value = base.value.clone();
        let reply = settings::save(&self.runtime, key.clone(), base, value.clone());
        self.saving.insert(key.clone());
        cx.spawn(async move |this, cx| {
            let result = match reply {
                Ok(reply) => reply.receive().await,
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |this, cx| {
                this.saving.remove(&key);
                match result {
                    Ok(setting) => {
                        let latest = this.desired.get(&key) == Some(&value);
                        if (latest || key != "capture_shared_screens")
                            && let Err(error) =
                                crate::platform::system_settings::apply(&key, &setting.value, cx)
                        {
                            cx.emit(error);
                        }
                        if key == "personalization_dictionary_terms" {
                            let before = super::pages::stored_terms(
                                previous_value.as_str().unwrap_or_default(),
                            );
                            let after = super::pages::stored_terms(
                                setting.value.as_str().unwrap_or_default(),
                            );
                            if after.len() > before.len() {
                                crate::telemetry::track(
                                    "dictionary_updated",
                                    &[
                                        ("operation", serde_json::json!("added")),
                                        ("term_count", serde_json::json!(after.len())),
                                        (
                                            "added_count",
                                            serde_json::json!(after.len() - before.len()),
                                        ),
                                    ],
                                );
                            } else if after.len() < before.len() {
                                crate::telemetry::track(
                                    "dictionary_updated",
                                    &[
                                        ("operation", serde_json::json!("removed")),
                                        ("term_count", serde_json::json!(after.len())),
                                        (
                                            "removed_count",
                                            serde_json::json!(before.len() - after.len()),
                                        ),
                                    ],
                                );
                            } else if after != before {
                                crate::telemetry::track(
                                    "dictionary_updated",
                                    &[
                                        ("operation", serde_json::json!("edited")),
                                        ("term_count", serde_json::json!(after.len())),
                                        ("edited_count", serde_json::json!(1)),
                                    ],
                                );
                            }
                        }
                        this.confirmed.insert(key.clone(), setting.clone());
                        if let Some(snapshot) = &mut this.snapshot {
                            Arc::make_mut(snapshot).insert(key.clone(), setting);
                        }
                        if let Some(snapshot) = &this.snapshot {
                            crate::telemetry::sync_settings_properties(snapshot);
                            if GENERAL_SETTINGS_KEYS.contains(&key.as_str()) {
                                let props: Vec<(&str, Value)> = GENERAL_SETTINGS_KEYS
                                    .iter()
                                    .map(|setting_key| {
                                        let enabled = snapshot
                                            .get(*setting_key)
                                            .map(|entry| entry.value == Value::Bool(true))
                                            .unwrap_or_else(|| {
                                                settings::definition(setting_key).ok().is_some_and(
                                                    |def| def.default == Value::Bool(true),
                                                )
                                            });
                                        (*setting_key, serde_json::json!(enabled))
                                    })
                                    .collect();
                                crate::telemetry::track("settings_changed", &props);
                            }
                        }
                        if matches!(key.as_str(), "app_icon" | "theme") {
                            this.apply_dock_icon(cx);
                        }
                        if latest {
                            this.desired.remove(&key);
                        } else {
                            this.flush(key, cx);
                        }
                    }
                    Err(error) => {
                        this.desired.remove(&key);
                        if key == "lock_app" {
                            crate::application::lock::save_failed(&value, cx);
                        }
                        if key == "ai_language" {
                            crate::i18n::set_locale(&this.text("ai_language"), cx);
                        }
                        cx.emit(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_advanced(&mut self, section: &'static str, cx: &mut Context<Self>) {
        if self.advanced.insert(section) {
            cx.notify();
        }
    }

    pub(super) fn advanced_open(&self) -> bool {
        self.advanced.contains(self.section)
    }

    pub(super) fn advanced_toggle(&self, colors: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let section = self.section;
        let label = crate::i18n::t_resolved("Advanced", cx);
        controls::disclosure(
            SharedString::from(format!("advanced-{section}")),
            label.text,
            self.advanced_open(),
            colors,
            cx.listener(move |this, _, _, cx| {
                if !this.advanced.remove(section) {
                    this.advanced.insert(section);
                }
                cx.notify();
            }),
        )
        .a11y_language(label.locale)
        .into_any_element()
    }

    pub fn select(&mut self, section: &'static str, cx: &mut Context<Self>) {
        if !self.active {
            self.active = true;
            self.watch(cx);
        }
        if self.section != section {
            self.menu = None;
            self.set_shortcut_capture(None, cx);
        }
        if section == "privacy" {
            self.lock_available = crate::platform::device_auth::available(cx);
        }
        if section == "meetings" && self.section != section {
            self.load_microphones(cx);
        }
        self.section = section;
        cx.notify();
    }

    fn apply_dock_icon(&mut self, cx: &mut Context<Self>) {
        if !cfg!(target_os = "macos") {
            return;
        }
        let effect = crate::platform::system_settings::dock_icon(
            &self.text("app_icon"),
            &self.text("theme"),
            settings::is_dark(cx),
        );
        if let Err(error) = crate::platform::system_settings::apply_effect(effect, cx) {
            cx.emit(error);
        }
    }

    fn load_microphones(&mut self, cx: &mut Context<Self>) {
        let Some(request) = cx
            .try_global::<crate::meeting::MeetingServices>()
            .and_then(|services| services.capture.devices().ok())
        else {
            return;
        };
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(devices)) = request.await {
                let _ = this.update(cx, |this, cx| {
                    this.microphones = devices.microphones;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn toggle_lock(&mut self, next: bool, cx: &mut Context<Self>) {
        use crate::platform::device_auth;
        self.lock_available = crate::application::lock::refresh_availability(cx);
        if !self.lock_available || self.authenticating {
            cx.notify();
            return;
        }
        self.authenticating = true;
        let reply = device_auth::authenticate(device_auth::CHANGE_LOCK_SETTINGS, cx);
        cx.spawn(async move |this, cx| {
            let authenticated = reply.await.unwrap_or(false);
            let _ = this.update(cx, |this, cx| {
                this.authenticating = false;
                if authenticated {
                    this.set("lock_app", Value::Bool(next), cx);
                    if next {
                        crate::application::lock::turn_on(cx);
                    } else {
                        crate::application::lock::cancel_turn_on(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn suspend(&mut self, cx: &mut gpui::App) {
        self.active = false;
        self.menu = None;
        self.cancellation.cancel();
        self.set_shortcut_capture(None, cx);
    }

    pub fn cancel_shortcut_capture(&mut self, cx: &mut Context<Self>) {
        if self.shortcut_capture.is_some() {
            self.set_shortcut_capture(None, cx);
            cx.notify();
        }
    }

    pub(super) fn set_shortcut_capture(
        &mut self,
        capture: Option<ShortcutCapture>,
        cx: &mut gpui::App,
    ) {
        self.shortcut_capture = capture;
        let capturing = capture.is_some();
        if let Some(status) = crate::recording_shortcut::RecordingShortcutStatus::global(cx) {
            status.update(cx, |status, cx| {
                status.set_capturing_shortcut(capturing, cx)
            });
        }
    }

    pub fn has_unsaved(&self, _: &gpui::App) -> bool {
        !self.desired.is_empty()
    }

    pub(super) fn switch_row(
        &self,
        key: &'static str,
        title: crate::i18n::LocalizedText,
        detail: Option<&'static str>,
        enabled: bool,
        colors: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let checked = self.flag(key);
        controls::locked_setting_row(
            title.text,
            detail.map(Into::into),
            self.lock_note(key, cx),
            false,
            controls::switch(
                SharedString::from(format!("switch-{key}")),
                checked,
                enabled && self.writable(key),
                colors,
                cx.listener(move |this, _, _, cx| this.set(key, Value::Bool(!checked), cx)),
            )
            .aria_label(title.text),
            colors,
        )
        .a11y_language(title.locale)
        .into_any_element()
    }

    pub(super) fn grouped_switch_row(
        &self,
        key: &'static str,
        title: crate::i18n::LocalizedText,
        detail: Option<&'static str>,
        enabled: bool,
        colors: &Theme,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<controls::Handler>) {
        let checked = self.flag(key);
        let toggle = (enabled && self.writable(key)).then(|| {
            Box::new(cx.listener(move |this, _, _, cx| this.set(key, Value::Bool(!checked), cx)))
                as controls::Handler
        });
        (
            self.switch_row(key, title, detail, enabled, colors, cx),
            toggle,
        )
    }

    pub(super) fn close_disabled_menu(
        &self,
        id: &'static str,
        enabled: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !enabled && self.menu == Some(id) {
            cx.defer_in(window, move |this, _, cx| {
                if this.menu == Some(id) {
                    this.menu = None;
                    cx.notify();
                }
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn dropdown_select(
        &self,
        id: &'static str,
        options: Vec<SelectOption>,
        selected: &str,
        placeholder: crate::i18n::LocalizedText,
        enabled: bool,
        searchable: bool,
        width: f32,
        on_select: impl Fn(&mut Self, String, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = theme(window);
        let selected_option = options
            .iter()
            .find(|option| option.value.as_ref() == selected);
        let trigger_locale = if placeholder.text.is_empty() {
            crate::i18n::SOURCE_LOCALE
        } else {
            placeholder.locale
        };
        let label = selected_option.map(|option| match &option.detail {
            Some(detail) if searchable => format!("{} ({detail})", option.label).into(),
            _ => option.label.clone(),
        });
        self.close_disabled_menu(id, enabled, window, cx);
        let open = enabled && self.menu == Some(id);
        let trigger = controls::select_trigger(id, label, placeholder.text, enabled, &colors)
            .aria_label(if placeholder.text.is_empty() {
                "Select"
            } else {
                placeholder.text
            })
            .aria_expanded(open)
            .when(enabled, |view| {
                let open_menu = move |this: &mut Self, cx: &mut Context<Self>| {
                    this.menu = Some(id);
                    if searchable {
                        let placeholder = crate::i18n::t("Search...", cx);
                        this.menu_search.update(cx, |search, cx| {
                            search.set_placeholder(placeholder);
                            search.set_text(String::new(), cx);
                        });
                    }
                    cx.notify();
                };
                view.on_click(cx.listener(move |this, _, _, cx| open_menu(this, cx)))
                    .a11y_press(cx, move |this, _, cx| open_menu(this, cx))
            });
        let trigger = crate::i18n::locale_scope(
            SharedString::from(format!("locale:{id}-trigger")),
            trigger_locale,
            trigger,
        );
        let on_select: OnSelect = Rc::new(on_select);
        let query = self.menu_search.read(cx).buffer.text.to_lowercase();
        let menu = open.then(|| {
            let visible = options
                .into_iter()
                .filter(|option| {
                    !searchable
                        || query.trim().is_empty()
                        || format!(
                            "{} {}",
                            option.label,
                            option.detail.as_deref().unwrap_or_default()
                        )
                        .to_lowercase()
                        .contains(query.trim())
                })
                .collect::<Vec<_>>();
            let empty = visible.is_empty();
            controls::menu_panel(&colors)
                .debug_selector(move || format!("{id}-menu"))
                .when(searchable, |view| view.w(px(width)))
                .when(searchable, |view| {
                    view.child(
                        div()
                            .h(px(36.))
                            .px_2()
                            .mb_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .border_b_1()
                            .border_color(colors.border)
                            .text_sm()
                            .child(controls::icon(
                                "Search01Icon.svg",
                                16.,
                                colors.muted_foreground,
                            ))
                            .child(div().flex_1().h(px(20.)).child(self.menu_search.clone())),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!("{id}-options")))
                        .max_h(px(250.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .when(empty, |view| {
                            let no_results = crate::i18n::t_resolved("No results found.", cx);
                            view.child(
                                div()
                                    .id("no-results")
                                    .a11y_text(no_results.text)
                                    .a11y_language(no_results.locale)
                                    .px_2()
                                    .py(px(6.))
                                    .text_sm()
                                    .text_color(colors.muted_foreground)
                                    .child(no_results.text),
                            )
                        })
                        .children(visible.into_iter().map(|option| {
                            let value = option.value.to_string();
                            let locale = option.locale;
                            let on_select = on_select.clone();
                            let item_id = SharedString::from(format!("{id}-{value}"));
                            let locale_id = SharedString::from(format!("locale:{id}-{value}"));
                            let item = if searchable {
                                controls::command_item(
                                    item_id,
                                    option.label,
                                    option.detail,
                                    value == selected,
                                    &colors,
                                )
                            } else {
                                controls::menu_item(
                                    item_id,
                                    option.label,
                                    option.detail,
                                    value == selected,
                                    &colors,
                                )
                            };
                            let item = item.on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                on_select(this, value.clone(), cx);
                                cx.notify();
                            }));
                            crate::i18n::locale_scope(locale_id, locale, item)
                        })),
                )
        });
        div()
            .relative()
            .w_full()
            .child(trigger)
            .child(controls::dropdown_focusing(
                SharedString::from(format!("{id}-menu")),
                menu,
                width > controls::CONTROL_WIDTH,
                searchable.then(|| self.menu_search.read(cx).focus_handle(cx)),
                |this: &mut Self| this.menu = None,
                window,
                cx,
            ))
            .into_any_element()
    }
}

impl Drop for PreferencesView {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

impl Render for PreferencesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme(window);
        let page = match self.section {
            "app" => self.general(window, cx),
            "shortcuts" => self.shortcuts(window, cx),
            "meetings" => self.meetings(window, cx),
            "privacy" => self.privacy(window, cx),
            "transcription" => self.vocabulary(window, cx),
            _ => div().into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let stroke = &event.keystroke;
                if this.shortcut_capture.is_none()
                    && stroke.key == "tab"
                    && !stroke.modifiers.control
                    && !stroke.modifiers.alt
                    && !stroke.modifiers.platform
                    && !stroke.modifiers.function
                {
                    if stroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.menu.take().is_some() {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .when_some(self.status.clone(), |view, status| {
                view.child(div().text_sm().text_color(colors.destructive).child(status))
            })
            .child(page)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use desktop_runtime::Profile;
    use gpui::{AppContext, TestAppContext};

    use super::*;

    fn settle(cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) {
        for _ in 0..400 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("settings view did not settle");
    }

    #[gpui::test]
    fn rapid_changes_to_one_setting_persist_the_last_value(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let view = cx.new(|cx| PreferencesView::new(runtime.clone(), None, cx));
        settle(cx, |cx| view.read_with(cx, |view, _| view.loaded()));

        view.update(cx, |view, cx| {
            for value in [true, false, true] {
                view.set("use_24_hour_time", Value::Bool(value), cx);
            }
            assert!(view.flag("use_24_hour_time"));
        });
        settle(cx, |cx| {
            view.read_with(cx, |view, cx| !view.has_unsaved(cx))
        });

        view.read_with(cx, |view, _| assert_eq!(view.status, None));
        let stored = futures::executor::block_on(async {
            let watch = settings::watch(&runtime).unwrap().receive().await.unwrap();
            let snapshot = settings::decode(&watch.snapshots.borrow().rows).unwrap();
            watch.unsubscribe().await.unwrap();
            snapshot
        });
        assert_eq!(stored["use_24_hour_time"].value, Value::Bool(true));
        assert_eq!(stored["use_24_hour_time"].source, "Synced");

        let reported = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let _subscription = cx.update(|cx| {
            let reported = reported.clone();
            cx.subscribe(&view, move |_, error: &ServiceError, _| {
                reported.borrow_mut().push(error.to_string())
            })
        });
        view.update(cx, |view, cx| {
            view.set("cloud_sync_enabled", Value::Bool(true), cx)
        });
        cx.run_until_parked();
        assert_eq!(reported.borrow().len(), 1);
        view.read_with(cx, |view, _| assert_eq!(view.status, None));
        #[cfg(target_os = "macos")]
        verify_shared_screen_toggle(&view, cx);
        drop(view);
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }

    #[cfg(target_os = "macos")]
    fn verify_shared_screen_toggle(view: &Entity<PreferencesView>, cx: &mut TestAppContext) {
        use crate::platform::system_settings::{Effect, Installed, SystemSettings};
        use crate::test_support::wait_until;
        use std::sync::atomic::{AtomicBool, Ordering};

        struct AccessRequested(AtomicBool);
        impl SystemSettings for AccessRequested {
            fn apply(&self, effect: Effect) -> desktop_runtime::Result<()> {
                if effect == Effect::RequestScreenRecording {
                    self.0.store(true, Ordering::SeqCst);
                }
                Ok(())
            }
        }

        let requested = Arc::new(AccessRequested(AtomicBool::new(false)));
        cx.update(|cx| cx.set_global(Installed(requested.clone())));
        let key = "capture_shared_screens";
        view.update(cx, |view, cx| {
            view.set(key, Value::Bool(true), cx);
            view.set(key, Value::Bool(false), cx);
        });
        wait_until(cx.executor(), "the queued disable to save", || {
            view.read_with(cx, |view, cx| !view.has_unsaved(cx))
        });
        assert!(!requested.0.load(Ordering::SeqCst));
        assert!(!view.read_with(cx, |view, _| view.flag(key)));

        view.update(cx, |view, cx| view.set(key, Value::Bool(true), cx));
        wait_until(cx.executor(), "the explicit enable to save", || {
            view.read_with(cx, |view, cx| !view.has_unsaved(cx))
        });
        assert!(requested.0.load(Ordering::SeqCst));
    }

    #[cfg(not(target_os = "windows"))]
    #[gpui::test]
    fn turning_microphone_detection_off_closes_its_open_delay_menu(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        cx.update(crate::ui::theme::UiFonts::init);
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let (view, cx) =
            cx.add_window_view(|_, cx| PreferencesView::new(runtime.clone(), None, cx));
        settle(cx, |cx| view.read_with(cx, |view, _| view.loaded()));
        cx.simulate_resize(gpui::size(px(900.), px(4000.)));
        view.update(cx, |view, cx| {
            view.select("meetings", cx);
            view.open_advanced("meetings", cx);
            view.menu = Some("mic_active_threshold");
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("mic_active_threshold-menu").is_some());

        view.update(cx, |view, cx| {
            view.set("notification_detect", Value::Bool(false), cx)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("mic_active_threshold-menu").is_none());
        assert_eq!(view.read_with(cx, |view, _| view.menu), None);

        view.update(cx, |view, cx| {
            view.set("notification_detect", Value::Bool(true), cx)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("mic_active_threshold-menu").is_none());

        drop(view);
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }

    #[gpui::test]
    fn typed_language_sits_on_the_chips_line_not_below_it(cx: &mut TestAppContext) {
        use gpui::EntityInputHandler;

        cx.executor().allow_parking();
        cx.update(crate::ui::theme::UiFonts::init);
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let (view, cx) =
            cx.add_window_view(|_, cx| PreferencesView::new(runtime.clone(), None, cx));
        settle(cx, |cx| view.read_with(cx, |view, _| view.loaded()));
        cx.simulate_resize(gpui::size(px(900.), px(4000.)));
        view.update(cx, |view, cx| {
            view.select("app", cx);
            view.set("spoken_languages", Value::String(r#"["ko"]"#.into()), cx);
            view.spoken_input
                .update(cx, |input, cx| input.set_text("x".into(), cx));
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();

        let chip = cx.debug_bounds("spoken-language-ko").unwrap();
        let input = view.read_with(cx, |view, _| view.spoken_input.clone());
        let line = input
            .update_in(cx, |input, window, cx| {
                input.bounds_for_range(0..1, chip, window, cx)
            })
            .unwrap();
        assert!(
            (line.center().y - chip.center().y).abs() < px(0.5),
            "typed text {line:?} is off the chip's centre {chip:?}"
        );
        assert_eq!(line.size.height, chip.size.height);

        drop(view);
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }

    #[gpui::test]
    fn managed_setting_is_locked_and_labelled(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let reply = runtime
            .submit(|services| async move {
                for table in ["app_settings", "managed_app_settings"] {
                    services
                        .executor
                        .execute(
                            format!("INSERT OR REPLACE INTO {table} (id, value_json) VALUES ('automatic_updates', 'false')"),
                            vec![],
                        )
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
                }
                Ok(())
            })
            .unwrap();
        futures::executor::block_on(reply.receive()).unwrap();
        let view = cx.new(|cx| PreferencesView::new(runtime.clone(), None, cx));
        settle(cx, |cx| view.read_with(cx, |view, _| view.loaded()));

        view.read_with(cx, |view, cx| {
            assert!(!view.writable("automatic_updates"));
            assert!(view.lock_note("automatic_updates", cx).is_some());
            assert!(view.writable("autostart"));
            assert!(view.lock_note("autostart", cx).is_none());
        });
        drop(view);
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }

    #[gpui::test]
    fn recording_shortcut_settings_validate_rebind_and_clear_persisted_value(
        cx: &mut TestAppContext,
    ) {
        cx.executor().allow_parking();
        cx.update(|cx| {
            crate::application::toasts::install(cx);
        });
        let invalid = |cx: &gpui::App| {
            crate::application::toasts::is_showing(
                super::super::pages::RECORDING_SHORTCUT_INVALID,
                cx,
            )
        };
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let view = cx.new(|cx| PreferencesView::new(runtime.clone(), None, cx));
        settle(cx, |cx| view.read_with(cx, |view, _| view.loaded()));

        view.read_with(cx, |view, _| {
            assert_eq!(view.text("recording_shortcut"), "")
        });

        view.update(cx, |view, cx| {
            view.save_recording_shortcut("Control+Alt+KeyR".into(), cx)
        });
        settle(cx, |cx| {
            view.read_with(cx, |view, cx| !view.has_unsaved(cx))
        });
        view.read_with(cx, |view, cx| {
            assert_eq!(view.text("recording_shortcut"), "Control+Alt+KeyR");
            assert!(!invalid(cx));
        });

        view.update(cx, |view, cx| {
            view.save_recording_shortcut("KeyR".into(), cx)
        });
        cx.run_until_parked();
        view.read_with(cx, |view, cx| {
            assert_eq!(view.text("recording_shortcut"), "Control+Alt+KeyR");
            assert!(invalid(cx));
        });

        view.update(cx, |view, cx| view.clear_recording_shortcut(cx));
        settle(cx, |cx| {
            view.read_with(cx, |view, cx| !view.has_unsaved(cx))
        });
        view.read_with(cx, |view, cx| {
            assert_eq!(view.text("recording_shortcut"), "");
            assert!(!invalid(cx));
        });

        drop(view);
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }

    struct FakeAuth(bool);

    impl crate::platform::device_auth::DeviceAuth for FakeAuth {
        fn available(&self) -> bool {
            true
        }

        fn authenticate(&self, _: &str) -> futures::channel::oneshot::Receiver<bool> {
            let (sender, receiver) = futures::channel::oneshot::channel();
            let _ = sender.send(self.0);
            receiver
        }
    }

    #[gpui::test]
    fn app_lock_changes_only_after_device_authentication(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let view = cx.new(|cx| PreferencesView::new(runtime.clone(), None, cx));
        settle(cx, |cx| view.read_with(cx, |view, _| view.loaded()));

        for (approved, expected) in [(false, false), (true, true)] {
            cx.update(|cx| {
                cx.set_global(crate::platform::device_auth::Installed(Arc::new(FakeAuth(
                    approved,
                ))))
            });
            view.update(cx, |view, cx| view.toggle_lock(true, cx));
            settle(cx, |cx| {
                view.read_with(cx, |view, cx| !view.authenticating && !view.has_unsaved(cx))
            });
            view.read_with(cx, |view, _| assert_eq!(view.flag("lock_app"), expected));
        }
        drop(view);
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }

    #[gpui::test]
    fn leaving_settings_while_recording_a_shortcut_resumes_global_shortcuts(
        cx: &mut TestAppContext,
    ) {
        cx.executor().allow_parking();
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let recording_status =
            cx.update(crate::recording_shortcut::RecordingShortcutStatus::install);
        let view = cx.new(|cx| PreferencesView::new(runtime.clone(), None, cx));
        view.update(cx, |view, cx| {
            view.set_shortcut_capture(Some(ShortcutCapture::Recording), cx)
        });
        assert!(recording_status.read_with(cx, |status, _| status.capturing_shortcut));
        cx.update(|_| drop(view));
        assert!(!recording_status.read_with(cx, |status, _| status.capturing_shortcut));

        cx.update(crate::ui::theme::UiFonts::init);
        let (view, cx) =
            cx.add_window_view(|_, cx| PreferencesView::new(runtime.clone(), None, cx));
        settle(cx, |cx| view.read_with(cx, |view, _| view.loaded()));
        cx.simulate_resize(gpui::size(px(900.), px(4000.)));
        view.update(cx, |view, cx| view.select("shortcuts", cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.update_in(cx, |view, window, cx| {
            view.set_shortcut_capture(Some(ShortcutCapture::Recording), cx);
            view.recording_shortcut_focus.focus(window, cx);
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(recording_status.read_with(cx, |status, _| status.capturing_shortcut));
        cx.simulate_keystrokes("tab");
        assert_eq!(view.read_with(cx, |view, _| view.shortcut_capture), None);
        assert!(!recording_status.read_with(cx, |status, _| status.capturing_shortcut));

        view.update(cx, |view, cx| {
            view.save_recording_shortcut("Control+Alt+KeyR".into(), cx)
        });
        settle(cx, |cx| {
            view.read_with(cx, |view, cx| !view.has_unsaved(cx))
        });
        let capture = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear(cx));
            view.update_in(cx, |view, window, cx| {
                view.toggle_shortcut_capture(ShortcutCapture::Recording, window, cx)
            });
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        let focused = |cx: &mut gpui::VisualTestContext| {
            view.update_in(cx, |view, window, _| {
                (
                    view.recording_shortcut_focus.is_focused(window),
                    view.recorder_focus[0].is_focused(window),
                )
            })
        };
        let capturing = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |view, _| view.shortcut_capture) == Some(ShortcutCapture::Recording)
        };

        capture(cx);
        cx.simulate_keystrokes("tab");
        assert_eq!(focused(cx), (false, true), "Tab reaches the clear button");
        assert!(capturing(cx));
        assert!(recording_status.read_with(cx, |status, _| status.capturing_shortcut));
        cx.simulate_keystrokes("shift-tab");
        assert_eq!(focused(cx), (true, false), "Shift-Tab returns to the field");
        assert!(capturing(cx));
        cx.simulate_keystrokes("tab");
        cx.simulate_keystrokes("tab");
        assert_eq!(
            focused(cx),
            (true, false),
            "Tab past the last button ends capture"
        );
        assert!(!capturing(cx));
        assert!(!recording_status.read_with(cx, |status, _| status.capturing_shortcut));

        capture(cx);
        cx.simulate_keystrokes("tab");
        cx.simulate_keystrokes("escape");
        assert_eq!(
            focused(cx),
            (true, false),
            "Escape on a button ends capture"
        );
        assert!(!capturing(cx));

        capture(cx);
        cx.simulate_keystrokes("tab");
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        settle(cx, |cx| {
            view.read_with(cx, |view, cx| !view.has_unsaved(cx))
        });
        view.read_with(cx, |view, _| {
            assert_eq!(view.text("recording_shortcut"), "");
            assert_eq!(view.shortcut_capture, None);
        });
        assert_eq!(
            focused(cx),
            (true, false),
            "focus returns to the shortcut button"
        );

        drop(view);
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }
}
