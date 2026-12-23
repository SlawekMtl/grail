use std::{collections::HashSet, sync::Arc, time::Duration};

use desktop_runtime::ServiceError;
use gpui::{Context, SharedString, Window};
use serde_json::{Value, json};

use super::{ApplicationView, toasts};
use crate::{
    contracts::ProductRoute,
    meeting::{capture::ALREADY_RECORDING, config::Setup},
    product::settings::{self, Snapshot},
};

const DISMISSALS_KEY: &str = "gpui_toast_dismissals";
const CAPTURE_SETUP_TOAST: &str = "capture-setup";

#[derive(Default)]
pub(super) struct Notifications {
    preferences: Option<Arc<Snapshot>>,
    shown: Option<(Notice, String)>,
    session_dismissed: HashSet<String>,
    stored: Option<Stored>,
    downloading: bool,
    downloads: Vec<(String, u8)>,
}

#[derive(Clone, Default, Debug, PartialEq)]
struct Stored {
    dismissed: Vec<String>,
}

impl Stored {
    fn decode(value: Option<&Value>) -> Self {
        let Some(value) = value else {
            return Self::default();
        };
        Self {
            dismissed: value["dismissed"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect(),
        }
    }

    fn encode(&self) -> String {
        json!({
            "dismissed": self.dismissed,
        })
        .to_string()
    }

    fn merge_shipping(&mut self, dismissed: Vec<String>) {
        for id in dismissed {
            if !self.dismissed.contains(&id) {
                self.dismissed.push(id);
            }
        }
    }
}

async fn shipping_dismissals(
    runtime: &desktop_runtime::RuntimeHandle,
    store: Arc<grail_desktop_identity::store_json::StoreJson>,
) -> Vec<String> {
    use crate::shipping_store::{DESKTOP, DISMISSED_TOASTS, read};
    let reply = runtime.service(move |_| read(store, DESKTOP, DISMISSED_TOASTS));
    let stored = match reply {
        Ok(reply) => reply.receive().await,
        Err(error) => Err(error),
    };
    match stored {
        Ok(value) => value
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default(),
        Err(error) => {
            tracing::warn!(%error, "the shipping app's dismissed notices were not read");
            Vec::new()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lifecycle {
    Condition,
    Session,
    Permanent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Transcription,
    Intelligence,
}

#[derive(Clone, Debug, PartialEq)]
struct Notice {
    id: String,
    dismissal: String,
    message: String,
    locale: &'static str,
    detail: Option<String>,
    action: Option<(crate::i18n::LocalizedText, Act)>,
    lifecycle: Lifecycle,
    error: bool,
    loading: bool,
    sticky: bool,
}

impl Notice {
    fn new(
        id: impl Into<String>,
        message: impl Into<String>,
        locale: &'static str,
        lifecycle: Lifecycle,
    ) -> Self {
        let id = id.into();
        Self {
            dismissal: id.clone(),
            id,
            message: message.into(),
            locale,
            detail: None,
            action: None,
            lifecycle,
            error: false,
            loading: false,
            sticky: false,
        }
    }

    fn presentation(&self) -> String {
        let (action_label, action_locale) = self
            .action
            .map(|(label, _)| (label.text, label.locale))
            .unwrap_or_default();
        format!(
            "{}:{}:{}:{}:{}:{}:{}:{}:{:?}:{:?}:{}",
            self.id,
            self.message,
            self.locale,
            self.detail.as_deref().unwrap_or_default(),
            self.error,
            self.loading,
            action_label,
            action_locale,
            self.action.map(|(_, act)| act),
            self.lifecycle,
            self.sticky,
        )
    }
}

struct Inputs<'a> {
    stt: (&'a str, &'a str),
    llm: (&'a str, &'a str),
    section: Option<&'a str>,
    downloads: &'a [(String, u8)],
    locale: &'static str,
}

fn configured_stt(provider: &str, model: &str) -> bool {
    provider == "local_file" && (model == "local-file" || model.starts_with("whisper-"))
}

fn registry(inputs: &Inputs) -> Vec<Notice> {
    let locale = inputs.locale;
    let usable_stt = configured_stt(inputs.stt.0, inputs.stt.1);
    let usable_llm = !inputs.llm.0.is_empty() && !inputs.llm.1.is_empty();
    let mut notices = Vec::new();
    if !inputs.downloads.is_empty() {
        let single = inputs.downloads.len() == 1;
        let (message, msg_locale) = if single {
            crate::i18n::tf_resolved_for(
                locale,
                "Downloading {downloadingModel}",
                &[("downloadingModel", &inputs.downloads[0].0)],
            )
        } else {
            let count = inputs.downloads.len().to_string();
            crate::i18n::tf_resolved_for(locale, "Downloading {0} models", &[("0", &count)])
        };
        notices.push(Notice {
            detail: Some(
                inputs
                    .downloads
                    .iter()
                    .map(|(name, percent)| {
                        if single {
                            format!("{percent}%")
                        } else {
                            format!("{name}: {percent}%")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            loading: true,
            ..Notice::new("downloading-model", message, msg_locale, Lifecycle::Session)
        });
    }
    if !usable_stt && inputs.section != Some("transcription") {
        let message = crate::i18n::t_resolved_for(locale, "Transcription provider needed");
        notices.push(Notice {
            action: Some((
                crate::i18n::t_resolved_for(locale, "Add"),
                Act::Transcription,
            )),
            ..Notice::new(
                "missing-stt",
                message.text,
                message.locale,
                Lifecycle::Condition,
            )
        });
    }
    if usable_stt && !usable_llm && inputs.section != Some("intelligence") {
        let message = crate::i18n::t_resolved_for(locale, "Language model needed");
        notices.push(Notice {
            action: Some((
                crate::i18n::t_resolved_for(locale, "Add"),
                Act::Intelligence,
            )),
            ..Notice::new(
                "missing-llm",
                message.text,
                message.locale,
                Lifecycle::Condition,
            )
        });
    }
    notices
}

impl Notifications {
    fn dismissed(&self, notice: &Notice) -> bool {
        if self.session_dismissed.contains(&notice.dismissal) {
            return true;
        }
        let Some(stored) = &self.stored else {
            return notice.lifecycle != Lifecycle::Condition;
        };
        match notice.lifecycle {
            Lifecycle::Condition | Lifecycle::Session => false,
            Lifecycle::Permanent => stored.dismissed.contains(&notice.dismissal),
        }
    }

    fn timed_out(&mut self, dismissal: String) {
        self.session_dismissed.insert(dismissal);
    }

    fn current(&self, notices: Vec<Notice>) -> Option<Notice> {
        notices.into_iter().find(|notice| !self.dismissed(notice))
    }

    pub(super) fn floating_bar_enabled(&self) -> bool {
        self.preferences
            .as_ref()
            .and_then(|snapshot| snapshot.get("floating_bar_enabled"))
            .and_then(|setting| setting.value.as_bool())
            .unwrap_or(true)
    }
}

fn choice<'a>(snapshot: &'a Snapshot, key: &str) -> &'a str {
    snapshot
        .get(key)
        .and_then(|setting| setting.value.as_str())
        .unwrap_or_default()
}

impl ApplicationView {
    pub(super) fn watch_preferences(&mut self, cx: &mut Context<Self>) {
        if self.preferences_task.is_some() {
            return;
        }
        let reply = settings::watch(&self.runtime);
        let runtime = self.runtime.clone();
        let shipping = crate::shipping_store::ShippingStore::get(cx);
        self.preferences_task = Some(cx.spawn(async move |this, cx| {
            let stored =
                crate::product::local::data::setting_value(&runtime, DISMISSALS_KEY.into()).await;
            let mut stored = Stored::decode(stored.ok().flatten().as_ref());
            if let Some(store) = shipping {
                stored.merge_shipping(shipping_dismissals(&runtime, store).await);
            }
            let _ = this.update(cx, |this, _| this.notifications.stored = Some(stored));
            let result = async { reply?.receive().await }.await;
            let mut watch = match result {
                Ok(watch) => watch,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| this.status(&error.to_string(), cx));
                    return;
                }
            };
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            loop {
                if let Some(error) = watch
                    .terminal_error()
                    .or_else(|| watch.errors.try_recv().ok())
                {
                    let _ = this.update(cx, |this, cx| this.status(&error.to_string(), cx));
                    break;
                }
                let rows = watch.snapshots.borrow_and_update().rows.clone();
                let snapshot = cx
                    .background_executor()
                    .spawn(async move { settings::decode(&rows).map(Arc::new) })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        match snapshot {
                            Ok(snapshot) => {
                                let settings::Timeline {
                                    use_24_hour_time,
                                    timezone,
                                    show_folder,
                                    show_tags,
                                } = settings::Timeline::new(&snapshot);
                                this.workspace.update(cx, |workspace, cx| {
                                    workspace.set_timeline_clock(use_24_hour_time, timezone, cx);
                                    workspace.set_timeline_metadata(show_folder, show_tags, cx);
                                    workspace.set_floating_bar_enabled(
                                        snapshot
                                            .get("floating_bar_enabled")
                                            .and_then(|setting| setting.value.as_bool())
                                            .unwrap_or(true),
                                        cx,
                                    );
                                });
                                this.notifications.preferences = Some(snapshot);
                                this.sync_floating_bar(cx);
                            }
                            Err(error) => {
                                this.notifications.preferences = None;
                                this.status(&error.to_string(), cx);
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                if watch.snapshots.changed().await.is_err() {
                    break;
                }
            }
            let _ = watch.unsubscribe().await;
        }));
    }

    pub(super) fn poll_downloads(&mut self, cx: &mut Context<Self>) {
        let downloads = self
            .native
            .as_ref()
            .map(|native| native.local.models.active_downloads())
            .unwrap_or_default();
        if downloads != self.notifications.downloads {
            self.notifications.downloads = downloads;
            cx.notify();
        }
    }

    fn notice(&mut self, cx: &mut Context<Self>) -> Option<Notice> {
        if self.closing || self.writers_paused {
            return None;
        }
        if super::startup::is_active(cx) || super::lock::is_gated(cx) {
            return None;
        }
        let snapshot = self.notifications.preferences.clone()?;
        let product = self.product.as_ref().map(|product| product.read(cx));
        if product.is_some_and(|product| matches!(product.route, ProductRoute::Onboarding)) {
            return None;
        }
        let section = product.map(|product| product.active_section());
        let downloads = self.notifications.downloads.clone();
        if self.notifications.downloading && downloads.is_empty() {
            self.notifications
                .session_dismissed
                .remove("downloading-model");
        }
        self.notifications.downloading = !downloads.is_empty();
        let locale = crate::i18n::current_locale(cx);
        let notices = if self.startup_error.is_some() {
            Vec::new()
        } else {
            registry(&Inputs {
                stt: (
                    choice(&snapshot, "current_stt_provider"),
                    choice(&snapshot, "current_stt_model"),
                ),
                llm: (
                    choice(&snapshot, "current_llm_provider"),
                    choice(&snapshot, "current_llm_model"),
                ),
                section,
                downloads: &downloads,
                locale,
            })
        };
        self.notifications.current(notices)
    }

    pub(super) fn sync_notice(&mut self, window: &Window, cx: &mut Context<Self>) {
        let notice = self.notice(cx);
        if let Some((shown, _)) = &self.notifications.shown
            && !toasts::is_showing(&shown.id, cx)
            && shown.sticky
        {
            self.notifications.shown = None;
        }
        let presentation = notice.as_ref().map(Notice::presentation);
        if self.notifications.shown.as_ref().map(|(_, shown)| shown) == presentation.as_ref() {
            return;
        }
        let previous = self.notifications.shown.take();
        self.notifications.shown = notice.clone().zip(presentation);
        cx.defer_in(window, move |this, _, cx| {
            if let Some((previous, _)) = previous
                && notice
                    .as_ref()
                    .is_none_or(|notice| notice.id != previous.id)
            {
                toasts::dismiss(&previous.id, cx);
            }
            if let Some(notice) = notice {
                toasts::show(this.notice_toast(notice, cx), cx);
            }
        });
    }

    pub(super) fn audio_stopped(&mut self, stopped_at_ms: u64, cx: &mut Context<Self>) {
        let seconds = stopped_at_ms / 1000;
        let at = if seconds >= 3600 {
            format!(
                "{}:{:02}:{:02}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60
            )
        } else {
            format!("{}:{:02}", seconds / 60, seconds % 60)
        };
        let (title, locale) =
            crate::i18n::tf_resolved("Audio stopped {0} into the recording", &[("0", &at)], cx);
        toasts::show(
            toasts::Toast::warning(title)
                .locale(locale)
                .description(crate::i18n::t(
                    "The rest of the meeting wasn't recorded. The note keeps what was captured.",
                    cx,
                ))
                .sticky(),
            cx,
        );
    }

    fn notice_toast(&self, notice: Notice, cx: &mut Context<Self>) -> toasts::Toast {
        let view = cx.entity().downgrade();
        let mut toast = if notice.loading {
            toasts::Toast::loading(notice.message.clone())
        } else if notice.error {
            toasts::Toast::error(notice.message.clone())
        } else {
            toasts::Toast::info(notice.message.clone())
        }
        .id(SharedString::from(notice.id.clone()))
        .locale(notice.locale)
        .dismissible(notice.lifecycle != Lifecycle::Condition);
        if notice.sticky {
            toast = toast
                .sticky()
                .dismiss_label(crate::i18n::t_resolved("Later", cx));
        }
        if let Some(detail) = notice.detail.clone() {
            toast = toast.description(detail);
        }
        if let Some((label, act)) = notice.action {
            let view = view.clone();
            toast = toast.localized_action(label, move |window, cx| {
                let _ = view.update(cx, |this, cx| this.notice_action(act, window, cx));
            });
        }
        let dismissal = notice.dismissal.clone();
        let timed_out = view.clone();
        toast
            .on_dismiss(move |_, cx| {
                let _ = view.update(cx, |this, cx| this.dismiss_notice(&notice, cx));
            })
            .on_timeout(move |cx| {
                let _ = timed_out.update(cx, |this, cx| {
                    this.notifications.timed_out(dismissal.clone());
                    cx.notify();
                });
            })
    }

    pub(super) fn capture_failed(&mut self, error: &ServiceError, cx: &mut Context<Self>) {
        if matches!(error, ServiceError::Failed(reason) if reason.as_ref() == ALREADY_RECORDING) {
            let reason = crate::i18n::t_resolved(ALREADY_RECORDING, cx);
            let toast = toasts::Toast::error(reason.text).locale(reason.locale);
            return toasts::show(toast.id(ALREADY_RECORDING), cx);
        }
        let Some(setup) = Setup::of(error) else {
            return self.status(&error.to_string(), cx);
        };
        let message = crate::i18n::t_resolved(setup.message(), cx);
        let toast = toasts::Toast::error(message.text).locale(message.locale);
        self.setup_toast(toast, setup, cx);
    }

    pub(super) fn recording_without_transcript(&mut self, setup: Setup, cx: &mut Context<Self>) {
        let title = crate::i18n::t_resolved("Recording without a transcript", cx);
        let toast = toasts::Toast::warning(title.text)
            .locale(title.locale)
            .description(setup.saved_audio_message(cx));
        toasts::show(toast.id(CAPTURE_SETUP_TOAST), cx);
    }

    pub(super) fn recording_without_transcript_failed(&mut self, cx: &mut Context<Self>) {
        toasts::dismiss(CAPTURE_SETUP_TOAST, cx);
    }

    pub(super) fn recorded_without_transcript(&mut self, setup: Setup, cx: &mut Context<Self>) {
        let title = crate::i18n::t_resolved("Recording saved without a transcript", cx);
        let toast = toasts::Toast::warning(title.text)
            .locale(title.locale)
            .description(crate::i18n::t(setup.message(), cx));
        self.setup_toast(toast, setup, cx);
    }

    fn setup_toast(&mut self, toast: toasts::Toast, _setup: Setup, cx: &mut Context<Self>) {
        let (label, act) = ("Open Settings", Act::Transcription);
        let view = cx.entity().downgrade();
        toasts::show(
            toast.id(CAPTURE_SETUP_TOAST).localized_action(
                crate::i18n::t_resolved(label, cx),
                move |window, cx| {
                    let _ = view.update(cx, |this, cx| this.notice_action(act, window, cx));
                },
            ),
            cx,
        );
    }

    fn notice_action(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Transcription => self.open_product(ProductRoute::Transcription, window, cx),
            Act::Intelligence => self.open_product(ProductRoute::Intelligence, window, cx),
        }
    }

    fn dismiss_notice(&mut self, notice: &Notice, cx: &mut Context<Self>) {
        let stored = self.notifications.stored.get_or_insert_default();
        match notice.lifecycle {
            Lifecycle::Condition => return,
            Lifecycle::Session => {
                self.notifications
                    .session_dismissed
                    .insert(notice.dismissal.clone());
                return;
            }
            Lifecycle::Permanent if !stored.dismissed.contains(&notice.dismissal) => {
                stored.dismissed.push(notice.dismissal.clone())
            }
            Lifecycle::Permanent => return,
        }
        self.save_dismissals(notice.lifecycle == Lifecycle::Permanent, cx);
    }

    fn save_dismissals(&mut self, permanent: bool, cx: &mut Context<Self>) {
        let stored = self.notifications.stored.get_or_insert_default();
        let value = stored.encode();
        let shipping = permanent
            .then(|| crate::shipping_store::ShippingStore::get(cx))
            .flatten()
            .map(|store| (store, json!(stored.dismissed)));
        let reply = self.runtime.submit(move |services| async move {
            if let Some((store, dismissed)) = shipping {
                use crate::shipping_store::{DESKTOP, DISMISSED_TOASTS, write};
                write(store, DESKTOP, DISMISSED_TOASTS, dismissed).await?;
            }
            services
                .executor
                .execute(
                    "INSERT INTO app_settings (id, value_json, updated_at) VALUES (?1, ?2, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) ON CONFLICT(id) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at".into(),
                    vec![json!(DISMISSALS_KEY), json!(value)],
                )
                .await
                .map(|_| ())
                .map_err(|error| desktop_runtime::ServiceError::Failed(error.to_string().into()))
        });
        cx.spawn(async move |this, cx| {
            if let Err(error) = async { reply?.receive().await }.await {
                let _ = this.update(cx, |this, cx| this.status(&error.to_string(), cx));
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn channel_runs_honor_notices_dismissed_in_the_shipping_app() {
        let root = tempfile::tempdir().unwrap();
        let (runtime, ready) = desktop_runtime::RuntimeHandle::start(desktop_runtime::Profile {
            database: root.path().join("library.sqlite"),
        })
        .unwrap();
        ready.receive().await.unwrap();
        let store = Arc::new(grail_desktop_identity::store_json::StoreJson::at(
            root.path().join("store.json"),
        ));
        store
            .set("desktop", "DismissedToasts", json!(["auth-promotion"]))
            .unwrap();
        let mut stored = Stored::decode(Some(&json!({"dismissed": ["x"]})));

        stored.merge_shipping(shipping_dismissals(&runtime, store).await);

        assert_eq!(stored.dismissed, ["x", "auth-promotion"]);
        runtime.shutdown().await.unwrap();
    }

    fn inputs<'a>(stt: (&'a str, &'a str), llm: (&'a str, &'a str)) -> Inputs<'a> {
        Inputs {
            stt,
            llm,
            section: None,
            downloads: &[],
            locale: crate::i18n::SOURCE_LOCALE,
        }
    }

    fn ids(notices: &[Notice]) -> Vec<&str> {
        notices.iter().map(|notice| notice.id.as_str()).collect()
    }

    #[test]
    fn registry_orders_notices_and_honors_tabs_meetings_and_dismissals() {
        let missing = ("", "");
        let local = ("local_file", "whisper-base");
        let llm = ("claude_code", "sonnet");
        assert_eq!(ids(&registry(&inputs(missing, missing))), ["missing-stt"]);
        assert!(
            registry(&Inputs {
                section: Some("transcription"),
                ..inputs(missing, missing)
            })
            .is_empty()
        );
        assert!(
            registry(&Inputs {
                section: Some("intelligence"),
                ..inputs(local, missing)
            })
            .is_empty()
        );
        assert_eq!(ids(&registry(&inputs(local, missing))), ["missing-llm"]);
        assert!(registry(&inputs(local, llm)).is_empty());
        let downloads = [("Whisper Base".to_owned(), 40)];
        let busy = Inputs {
            downloads: &downloads,
            ..inputs(missing, llm)
        };
        assert_eq!(ids(&registry(&busy)), ["downloading-model", "missing-stt"]);
        assert_eq!(registry(&busy)[0].message, "Downloading Whisper Base");

        let mut notifications = Notifications::default();
        let notices = registry(&busy);
        assert_eq!(
            notifications
                .current(notices.clone())
                .map(|notice| notice.id),
            Some("missing-stt".into()),
            "session notices wait for stored dismissals"
        );
        notifications.stored = Some(Stored::default());
        for next in [Some("downloading-model"), Some("missing-stt"), None] {
            let shown = notifications.current(notices.clone());
            assert_eq!(shown.as_ref().map(|notice| notice.id.as_str()), next);
            if let Some(shown) = shown {
                notifications.timed_out(shown.dismissal);
            }
        }
        assert_eq!(
            Stored::decode(Some(&json!({"dismissed": ["auth-promotion"]}))),
            Stored {
                dismissed: vec!["auth-promotion".into()],
            }
        );
    }
}
