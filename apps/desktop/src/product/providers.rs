//! The model picker on the Transcription and Intelligence settings pages.
//!
//! Transcription runs on device with Whisper (`local_file`) and summaries run
//! through the user's Claude Code CLI (`claude_code`), so each page picks a
//! model for its one provider.

use std::collections::{BTreeMap, BTreeSet};

use desktop_runtime::{Result, ServiceError};
use gpui::{Context, Div, FontWeight, Render, SharedString, Stateful, Window, div, prelude::*, px};
use grail_db_execute::TransactionStatement;
use serde_json::{Value, json};

use crate::{
    meeting::{
        claude_code,
        config::{OnDeviceStatus, ProviderKind, ProviderServices},
    },
    ui::theme::{Theme, radius, theme},
};

use super::{
    controls::{self, section_title as heading},
    provider_catalog::{self, ProviderInfo},
};
use crate::ui::a11y::Accessible;

impl gpui::Global for ProviderServices {}

pub struct DownloadModel(pub String);

/// Counts transcription picks across views, so a download that finishes after
/// its view closed is saved only if no later pick replaced it.
#[derive(Default)]
struct TranscriptionPicks(u64);

impl gpui::Global for TranscriptionPicks {}

impl gpui::EventEmitter<DownloadModel> for ProviderView {}

/// Whether the saved transcription model can transcribe now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptionModel {
    /// The saved settings or the on-device model status are still loading.
    Loading,
    /// No Whisper model is saved.
    Unselected,
    NotDownloaded {
        model: String,
        label: String,
    },
    Downloading {
        label: String,
        percent: Option<u8>,
    },
    Ready {
        label: String,
    },
}

const LOCAL_FILE: &str = "local-file";

const KEYS: [&str; 5] = [
    "current_stt_provider",
    "current_stt_model",
    "local_stt_model_path",
    "current_llm_provider",
    "current_llm_model",
];

fn compare_and_set(key: &str, value: &Value, original: Option<&str>) -> TransactionStatement {
    TransactionStatement {
        sql: "INSERT INTO app_settings (id,value_json,updated_at) SELECT ?1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE (SELECT value_json FROM app_settings WHERE id=?1) IS ?3 ON CONFLICT(id) DO UPDATE SET value_json=excluded.value_json,updated_at=excluded.updated_at".into(),
        params: vec![json!(key), json!(value.to_string()), json!(original)],
        expected_rows_affected: Some(1),
    }
}

fn failure(message: impl ToString) -> ServiceError {
    ServiceError::Failed(message.to_string().into())
}

fn catalog(kind: ProviderKind) -> &'static ProviderInfo {
    match kind {
        ProviderKind::Stt => &provider_catalog::STT[0],
        ProviderKind::Llm => &provider_catalog::LLM[0],
    }
}

/// The saved provider settings: the stored rows, for compare-and-set writes,
/// and the effective values, which include schema defaults.
#[derive(Clone, Default)]
struct Snapshot {
    raw: BTreeMap<String, String>,
    current: BTreeMap<&'static str, String>,
    managed: BTreeSet<&'static str>,
}

impl Snapshot {
    fn value(&self, key: &str) -> &str {
        self.current.get(key).map_or("", String::as_str)
    }

    fn upsert(&self, key: &str, value: Value) -> TransactionStatement {
        compare_and_set(key, &value, self.raw.get(key).map(String::as_str))
    }

    fn choice(&self, kind: ProviderKind, model: &str) -> Vec<TransactionStatement> {
        vec![
            self.upsert(
                &format!("current_{}_provider", kind.key()),
                json!(catalog(kind).id),
            ),
            self.upsert(&format!("current_{}_model", kind.key()), json!(model)),
        ]
    }

    fn local_file(&self, path: &str) -> Vec<TransactionStatement> {
        let mut statements = self.choice(ProviderKind::Stt, LOCAL_FILE);
        statements.push(self.upsert("local_stt_model_path", json!(path)));
        statements
    }
}

async fn load(runtime: desktop_runtime::RuntimeHandle) -> Result<Snapshot> {
    let preferences = crate::meeting::config::preferences(&runtime).await?;
    let rows = runtime
        .submit(|services| async move {
            services
                .executor
                .execute(
                    "SELECT id, value_json FROM app_settings WHERE id IN (SELECT value FROM json_each(?1))".into(),
                    vec![json!(serde_json::to_string(&KEYS).map_err(failure)?)],
                )
                .await
                .map_err(failure)
        })?
        .receive()
        .await?;
    let mut raw = BTreeMap::new();
    for row in rows {
        let id = row["id"]
            .as_str()
            .ok_or_else(|| failure("Invalid setting ID"))?;
        let value = row["value_json"]
            .as_str()
            .ok_or_else(|| failure("Invalid setting value"))?;
        raw.insert(id.to_owned(), value.to_owned());
    }
    Ok(Snapshot {
        raw,
        current: KEYS.map(|key| (key, preferences.text(key))).into(),
        managed: KEYS
            .into_iter()
            .filter(|key| preferences.managed(key))
            .collect(),
    })
}

async fn save(
    runtime: desktop_runtime::RuntimeHandle,
    statements: Vec<TransactionStatement>,
) -> Result<()> {
    runtime
        .submit(move |services| async move {
            services
                .executor
                .execute_transaction(statements)
                .await
                .map_err(failure)?;
            Ok(())
        })?
        .receive()
        .await
}

pub struct ProviderView {
    services: ProviderServices,
    kind: ProviderKind,
    snapshot: Option<Snapshot>,
    on_device: Option<OnDeviceStatus>,
    on_device_loading: bool,
    loading: bool,
    saving: bool,
    downloading: Option<String>,
    menu: bool,
    status: String,
}

impl ProviderView {
    pub fn new(services: ProviderServices, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            services,
            kind: ProviderKind::Stt,
            snapshot: None,
            on_device: None,
            on_device_loading: false,
            loading: false,
            saving: false,
            downloading: None,
            menu: false,
            status: String::new(),
        };
        view.reload(cx);
        view
    }

    pub fn select_kind(&mut self, kind: ProviderKind, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if self.kind != kind {
            self.kind = kind;
            self.status.clear();
        }
        self.menu = false;
        self.refresh_on_device(cx);
    }

    pub fn has_unsaved(&self) -> bool {
        self.saving
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.saving || self.downloading.is_some() {
            self.refresh_on_device(cx);
        } else {
            self.reload(cx);
        }
    }

    pub fn download_failed(&mut self, model: &str, error: String, cx: &mut Context<Self>) {
        if self.downloading.as_deref() == Some(model) {
            self.downloading = None;
            self.status = error;
            cx.notify();
        }
    }

    fn refresh_on_device(&mut self, cx: &mut Context<Self>) {
        if self.on_device_loading {
            return;
        }
        self.on_device_loading = true;
        let on_device = (self.services.on_device)();
        cx.spawn(async move |this, cx| {
            let status = on_device.await;
            let _ = this.update(cx, |this, cx| {
                this.on_device = Some(status);
                this.on_device_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.on_device_loading = true;
        let runtime = self.services.runtime.clone();
        let reply = self
            .services
            .runtime
            .service(move |_| async move { load(runtime).await });
        let on_device = (self.services.on_device)();
        cx.spawn(async move |this, cx| {
            let snapshot = async {
                match reply {
                    Ok(reply) => reply.receive().await,
                    Err(error) => Err(error),
                }
            };
            let (result, status) = futures::future::join(snapshot, on_device).await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                this.on_device = Some(status);
                this.on_device_loading = false;
                match result {
                    Ok(snapshot) => this.snapshot = Some(snapshot),
                    Err(ServiceError::Cancelled) => {}
                    Err(error) => this.status = error.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn locked(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| {
            [
                format!("current_{}_provider", self.kind.key()),
                format!("current_{}_model", self.kind.key()),
            ]
            .iter()
            .any(|key| snapshot.managed.contains(key.as_str()))
        })
    }

    /// The saved model, when the saved provider is this page's provider.
    fn current_model(&self) -> Option<&str> {
        let snapshot = self.snapshot.as_ref()?;
        let kind = self.kind.key();
        (snapshot.value(&format!("current_{kind}_provider")) == catalog(self.kind).id)
            .then(|| snapshot.value(&format!("current_{kind}_model")))
            .filter(|model| !model.is_empty())
    }

    fn unavailable(&self) -> Option<&'static str> {
        match self.kind {
            ProviderKind::Stt => super::local::whisper::unavailable(),
            ProviderKind::Llm => (!claude_code::installed()).then_some(claude_code::NOT_INSTALLED),
        }
    }

    fn installed(&self, model: &str) -> bool {
        self.on_device
            .as_ref()
            .is_some_and(|status| status.installed_stt_models.contains(model))
    }

    fn download_percent(&self, model: &str) -> Option<u8> {
        match self.on_device.as_ref()?.stt_downloads.get(model)? {
            grail_model_downloader::DownloadStatus::Downloading(percent) => Some(*percent),
            _ => None,
        }
    }

    /// Model id, label, and a tag shown beside it.
    fn options(&self, cx: &gpui::App) -> Vec<(String, String, Option<SharedString>)> {
        match self.kind {
            ProviderKind::Stt => provider_catalog::stt_models(catalog(self.kind).id)
                .iter()
                .map(|model| {
                    let tag = (*model != LOCAL_FILE && !self.installed(model)).then(|| {
                        SharedString::from(match self.download_percent(model) {
                            Some(percent) => {
                                format!("{} {percent}%", crate::i18n::t("Downloading", cx))
                            }
                            None => crate::i18n::t("Download", cx).to_owned(),
                        })
                    });
                    (
                        (*model).to_owned(),
                        provider_catalog::stt_model_label(model).to_owned(),
                        tag,
                    )
                })
                .collect(),
            ProviderKind::Llm => claude_code::MODELS
                .iter()
                .map(|(id, label)| ((*id).to_owned(), (*label).to_owned(), None))
                .collect(),
        }
    }

    fn toggle_menu(&mut self, cx: &mut Context<Self>) {
        self.menu = !self.menu;
        if self.menu {
            self.refresh_on_device(cx);
        }
        cx.notify();
    }

    /// The state of the saved transcription model; only meaningful on the
    /// transcription kind.
    pub fn transcription_model(&self) -> TranscriptionModel {
        if let Some(model) = &self.downloading {
            return TranscriptionModel::Downloading {
                label: provider_catalog::stt_model_label(model).to_owned(),
                percent: self.download_percent(model),
            };
        }
        if self.snapshot.is_none() || self.on_device.is_none() {
            return TranscriptionModel::Loading;
        }
        let Some(model) = self.current_model() else {
            return TranscriptionModel::Unselected;
        };
        if model == LOCAL_FILE {
            return match std::path::Path::new(&self.model_file_path()).file_name() {
                Some(name) => TranscriptionModel::Ready {
                    label: name.to_string_lossy().into_owned(),
                },
                None => TranscriptionModel::Unselected,
            };
        }
        let label = provider_catalog::stt_model_label(model).to_owned();
        if self.installed(model) {
            TranscriptionModel::Ready { label }
        } else {
            TranscriptionModel::NotDownloaded {
                model: model.to_owned(),
                label,
            }
        }
    }

    pub(crate) fn pick(&mut self, model: String, cx: &mut Context<Self>) {
        self.menu = false;
        self.status.clear();
        if self.kind == ProviderKind::Stt {
            if self.downloading.as_ref() == Some(&model) {
                cx.notify();
                return;
            }
            self.downloading = None;
            cx.default_global::<TranscriptionPicks>().0 += 1;
            if model == LOCAL_FILE {
                self.choose_model_file(cx);
            } else if !self.installed(&model) {
                self.download(model, cx);
            } else {
                self.use_model(model, cx);
            }
        } else {
            self.use_model(model, cx);
        }
        cx.notify();
    }

    fn use_model(&mut self, model: String, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot.clone() else {
            return;
        };
        if self.saving {
            self.status =
                "Wait for the current change to finish, then pick the model again.".into();
            return;
        }
        if self.current_model() == Some(model.as_str()) {
            return;
        }
        let statements = snapshot.choice(self.kind, &model);
        self.finish(save(self.services.runtime.clone(), statements), cx);
    }

    fn finish(
        &mut self,
        work: impl std::future::Future<Output = Result<()>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.saving = true;
        let reply = self.services.runtime.service(move |_| work);
        cx.spawn(async move |this, cx| {
            let result = match reply {
                Ok(reply) => reply.receive().await,
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                if let Err(error) = result {
                    this.status = format!(
                        "{}: {error}",
                        crate::i18n::t("Could not save the model", cx)
                    );
                }
                this.reload(cx);
            });
        })
        .detach();
    }

    fn download(&mut self, model: String, cx: &mut Context<Self>) {
        let label = provider_catalog::stt_model_label(&model).to_owned();
        self.downloading = Some(model.clone());
        if self.download_percent(&model).is_none() {
            cx.emit(DownloadModel(model.clone()));
        }
        let mut earlier_failure = match self
            .on_device
            .as_ref()
            .and_then(|status| status.stt_downloads.get(&model))
        {
            Some(grail_model_downloader::DownloadStatus::Failed(error)) => Some(error.clone()),
            _ => None,
        };
        let pick = cx.default_global::<TranscriptionPicks>().0;
        let on_device = self.services.on_device.clone();
        let runtime = self.services.runtime.clone();
        let mut statements = self
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.choice(ProviderKind::Stt, &model));
        cx.spawn(async move |this, cx| {
            let mut idle = 0;
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                if this
                    .read_with(cx, |this, _| this.downloading.as_ref() != Some(&model))
                    .unwrap_or(false)
                {
                    return;
                }
                let status = on_device().await;
                let installed = status.installed_stt_models.contains(&model);
                let failed = match status.stt_downloads.get(&model) {
                    Some(grail_model_downloader::DownloadStatus::Failed(error))
                        if earlier_failure.as_ref() != Some(error) =>
                    {
                        Some(error.clone())
                    }
                    Some(grail_model_downloader::DownloadStatus::Downloading(_)) => {
                        earlier_failure = None;
                        idle = 0;
                        None
                    }
                    _ => {
                        idle += usize::from(!installed);
                        None
                    }
                };
                let gave_up = idle >= 10;
                let open = this
                    .update(cx, |this, cx| {
                        if this.downloading.as_ref() != Some(&model) {
                            return;
                        }
                        this.on_device = Some(status);
                        cx.notify();
                        if installed {
                            this.downloading = None;
                            this.use_model(model.clone(), cx);
                        } else if let Some(error) = &failed {
                            this.downloading = None;
                            this.status = format!("Couldn't download {label}: {error}");
                        } else if gave_up {
                            this.downloading = None;
                            this.status = format!("{label} didn't start downloading. Try again.");
                        }
                    })
                    .is_ok();
                if !open
                    && installed
                    && cx.update(|cx| cx.try_global::<TranscriptionPicks>().map(|picks| picks.0))
                        == Some(pick)
                    && let Some(statements) = statements.take()
                {
                    if let Err(error) = save(runtime, statements).await {
                        tracing::error!(%error, "a downloaded transcription model was not saved");
                    }
                    return;
                }
                if installed || failed.is_some() || gave_up {
                    return;
                }
            }
        })
        .detach();
    }

    fn model_file_path(&self) -> String {
        self.snapshot
            .as_ref()
            .map(|snapshot| snapshot.value("local_stt_model_path").to_owned())
            .unwrap_or_default()
    }

    fn choose_model_file(&mut self, cx: &mut Context<Self>) {
        let title = crate::i18n::t("Choose a transcription model", cx);
        let filter = crate::i18n::t("whisper.cpp models", cx);
        let current = std::path::PathBuf::from(self.model_file_path());
        cx.spawn(async move |this, cx| {
            let file = crate::platform::os::dialog(|| {
                let dialog = crate::platform::os::file_dialog()
                    .set_title(title)
                    .add_filter(filter, &["bin", "gguf"]);
                match current.parent().filter(|folder| folder.is_dir()) {
                    Some(folder) => dialog.set_directory(folder),
                    None => dialog,
                }
                .pick_file()
            })
            .await;
            if let Some(file) = file {
                let _ = this.update(cx, |this, cx| {
                    this.use_model_file(file.path().to_owned(), cx)
                });
            }
        })
        .detach();
    }

    fn use_model_file(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        if self.saving {
            self.status =
                "Wait for the current change to finish, then choose the model again.".into();
            cx.notify();
            return;
        }
        let Some(snapshot) = self.snapshot.clone() else {
            return;
        };
        let local = self.services.local.clone();
        let runtime = self.services.runtime.clone();
        self.finish(
            async move {
                let file = super::local::whisper::inspect(&path)?;
                local(crate::meeting::config::LocalRequest {
                    model: LOCAL_FILE.into(),
                    file: Some(file.path.clone()),
                })
                .await?;
                save(runtime, snapshot.local_file(&file.path.to_string_lossy())).await
            },
            cx,
        );
        cx.notify();
    }

    fn display(&self, cx: &gpui::App) -> Option<String> {
        if let Some(model) = &self.downloading {
            return Some(provider_catalog::stt_model_label(model).to_owned());
        }
        let model = self.current_model()?;
        if self.kind == ProviderKind::Stt && model == LOCAL_FILE {
            return std::path::Path::new(&self.model_file_path())
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
        }
        Some(
            self.options(cx)
                .into_iter()
                .find(|(id, ..)| id == model)
                .map_or_else(|| model.to_owned(), |(_, label, _)| label),
        )
    }

    fn trigger(&self, colors: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let info = catalog(self.kind);
        let display = self.display(cx);
        let progress =
            self.downloading
                .as_deref()
                .map(|model| match self.download_percent(model) {
                    Some(percent) => format!("{} {percent}%", crate::i18n::t("Downloading", cx)),
                    None => crate::i18n::t("Downloading", cx).to_owned(),
                });
        let enabled = !self.locked()
            && self.snapshot.is_some()
            && (self.kind == ProviderKind::Llm || self.unavailable().is_none());
        let open = self.menu && enabled;
        let value: SharedString = display
            .clone()
            .unwrap_or_else(|| crate::i18n::t("Select a model", cx).to_owned())
            .into();
        let trigger = div()
            .id("model-select")
            .debug_selector(|| "model-select".into())
            .role(gpui::Role::ComboBox)
            .aria_label(crate::i18n::t("Default model", cx))
            .aria_value(value.clone())
            .aria_expanded(open)
            .a11y_disabled(!enabled)
            .h(px(32.))
            .max_w(px(340.))
            .min_w_0()
            .px_3()
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(radius::FULL)
            .border_1()
            .border_color(colors.input)
            .bg(if open {
                colors.accent
            } else {
                colors.background
            })
            .text_sm()
            .font_weight(crate::ui::theme::MEDIUM)
            .when(!enabled, |view| view.opacity(0.5))
            .when(enabled, |view| {
                view.cursor_pointer()
                    .hover(|style| style.bg(colors.accent))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(cx)))
            })
            .child(provider_logo(info, 14., colors))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .when(display.is_none(), |view| {
                        view.text_color(colors.muted_foreground)
                    })
                    .child(value),
            )
            .children(progress.map(|progress| {
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(colors.muted_foreground)
                    .child(progress)
            }))
            .child(controls::icon(
                "ArrowDown01Icon.svg",
                14.,
                colors.muted_foreground,
            ));
        let menu = open.then(|| self.menu(colors, window, cx));
        div().min_w_0().flex().items_center().child(
            div()
                .relative()
                .min_w_0()
                .child(trigger)
                .child(controls::dropdown(
                    "model-picker-menu",
                    menu,
                    true,
                    |this: &mut Self| this.menu = false,
                    window,
                    cx,
                )),
        )
    }

    fn menu(&self, colors: &Theme, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let info = catalog(self.kind);
        let current = self.current_model().map(str::to_owned);
        let items = self
            .options(cx)
            .into_iter()
            .map(|(model, label, tag)| {
                let selected = current.as_deref() == Some(model.as_str());
                let option = SharedString::from(format!("model-option-{}:{model}", info.id));
                div()
                    .id(option.clone())
                    .debug_selector(move || option.to_string())
                    .a11y_option(SharedString::from(label.clone()), selected)
                    .min_h(px(32.))
                    .py_1()
                    .px_2()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .rounded(radius::LG)
                    .text_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.accent))
                    .when(selected, |view| view.font_weight(crate::ui::theme::MEDIUM))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(model.clone(), cx)))
                    .child(selected_logo(info, selected, colors))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .when_some(tag, |view, tag| {
                        view.child(
                            div()
                                .flex_shrink_0()
                                .max_w(px(110.))
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::NORMAL)
                                .text_color(colors.muted_foreground)
                                .child(tag),
                        )
                    })
            })
            .collect::<Vec<_>>();
        div()
            .id("model-picker")
            .debug_selector(|| "model-picker".into())
            .mt_1()
            .w(px(320.))
            .max_w(window.viewport_size().width - px(32.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(radius::XL)
            .border_1()
            .border_color(colors.border)
            .bg(colors.popover)
            .text_color(colors.popover_foreground)
            .shadow_md()
            .occlude()
            .child(
                div()
                    .id("model-picker-list")
                    .debug_selector(|| "model-picker-list".into())
                    .role(gpui::Role::ListBox)
                    .max_h(px(288.))
                    .overflow_y_scroll()
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .children(items),
            )
    }
}

pub(super) fn provider_logo(info: &ProviderInfo, size: f32, colors: &Theme) -> gpui::AnyElement {
    let logo = SharedString::from(format!("product/providers/{}.svg", info.id));
    if let Some(bytes) = super::assets::load(&logo) {
        return if bytes.windows(12).any(|window| window == b"currentColor") {
            gpui::svg()
                .path(logo)
                .size(px(size))
                .flex_shrink_0()
                .text_color(colors.foreground)
                .into_any_element()
        } else {
            gpui::img(logo)
                .size(px(size))
                .flex_shrink_0()
                .into_any_element()
        };
    }
    gpui::svg()
        .path("product/AudioWaveformIcon.svg")
        .size(px(size))
        .flex_shrink_0()
        .text_color(colors.foreground)
        .into_any_element()
}

fn check_badge(size: f32, ring: gpui::Hsla, colors: &Theme) -> Div {
    let success: gpui::Hsla = if colors.background.l < 0.5 {
        gpui::rgb(0x34d399).into()
    } else {
        gpui::rgb(0x059669).into()
    };
    div()
        .absolute()
        .right(px(-size / 3.))
        .bottom(px(-size / 3.))
        .size(px(size))
        .rounded(radius::FULL)
        .border_2()
        .border_color(ring)
        .bg(success)
        .flex()
        .items_center()
        .justify_center()
        .child(controls::icon(
            "product/CheckIconBold.svg",
            size * 0.55,
            colors.background,
        ))
}

fn selected_logo(info: &ProviderInfo, selected: bool, colors: &Theme) -> Div {
    div()
        .relative()
        .size(px(16.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(provider_logo(info, 14., colors))
        .when(selected, |view| {
            view.child(check_badge(12., colors.popover, colors))
        })
}

fn group(colors: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(radius::GROUP)
        .border_1()
        .border_color(colors.border)
        .bg(colors.card)
}

impl Render for ProviderView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme(window);
        let locked = self.locked();
        let trigger = self.trigger(&colors, window, cx);
        let detail = match self.kind {
            ProviderKind::Stt => {
                "Meetings are transcribed on this device with Whisper. Picking a model downloads it. Downloaded models are listed under On-device models."
            }
            ProviderKind::Llm => {
                "Summaries run through Claude Code on this computer and count against your Claude plan."
            }
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .when(locked, |view| {
                let text = crate::i18n::t_resolved(
                    "Some settings on this page are set by your IT administrator.",
                    cx,
                );
                view.child(controls::lock_banner(text.text, &colors).a11y_language(text.locale))
            })
            .child(heading(crate::i18n::t("Model", cx)))
            .child(
                group(&colors).child(
                    div()
                        .min_h(px(60.))
                        .px_4()
                        .py_3()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_sm()
                                        .line_height(px(20.))
                                        .font_weight(crate::ui::theme::MEDIUM)
                                        .child(crate::i18n::t("Default model", cx)),
                                )
                                .when(locked, |view| {
                                    view.child(controls::lock_note(
                                        "lock:model-being-used",
                                        crate::i18n::t_resolved("Set by your IT administrator", cx),
                                        &colors,
                                    ))
                                }),
                        )
                        .child(trigger),
                ),
            )
            .child(controls::description(crate::i18n::t(detail, cx), &colors))
            .when_some(self.unavailable(), |view, reason| {
                view.child(controls::description(crate::i18n::t(reason, cx), &colors))
            })
            .when(!self.status.is_empty(), |view| {
                view.child(controls::description(self.status.clone(), &colors))
            })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::{AppContext, Entity, TestAppContext};

    use super::*;

    struct Fixture {
        view: Entity<ProviderView>,
        runtime: desktop_runtime::RuntimeHandle,
        services: ProviderServices,
        on_device: Arc<std::sync::Mutex<OnDeviceStatus>>,
        _directory: tempfile::TempDir,
    }

    fn fixture(kind: ProviderKind, cx: &mut TestAppContext) -> Fixture {
        cx.executor().allow_parking();
        let directory = tempfile::tempdir().unwrap();
        let (runtime, ready) = desktop_runtime::RuntimeHandle::start(desktop_runtime::Profile {
            database: directory.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let on_device = Arc::new(std::sync::Mutex::new(OnDeviceStatus::default()));
        let on_device_state = on_device.clone();
        let services = ProviderServices {
            runtime: runtime.clone(),
            local: Arc::new(|_| Box::pin(async { Err(ServiceError::Closed) })),
            on_device: Arc::new(move || {
                let status = on_device_state.lock().unwrap().clone();
                Box::pin(async move { status })
            }),
        };
        let view = cx.new(|cx| {
            let mut view = ProviderView::new(services.clone(), cx);
            view.select_kind(kind, cx);
            view
        });
        let fixture = Fixture {
            view,
            runtime,
            services,
            on_device,
            _directory: directory,
        };
        fixture.settle(cx);
        fixture
    }

    impl Fixture {
        fn settle(&self, cx: &mut TestAppContext) {
            for _ in 0..400 {
                cx.run_until_parked();
                if self.view.read_with(cx, |view, _| {
                    view.snapshot.is_some()
                        && !view.loading
                        && !view.saving
                        && view.on_device.is_some()
                        && !view.on_device_loading
                }) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("provider view did not settle");
        }

        fn pick(&self, model: &str, cx: &mut TestAppContext) {
            let model = model.to_owned();
            self.view.update(cx, |view, cx| view.pick(model, cx));
            self.settle(cx);
        }

        fn install(&self, model: &str) {
            self.on_device
                .lock()
                .unwrap()
                .installed_stt_models
                .insert(model.into());
        }

        fn setting(&self, key: &'static str) -> Option<String> {
            let rows = futures::executor::block_on(
                self.runtime
                    .submit(move |services| async move {
                        services
                            .executor
                            .execute(
                                "SELECT value_json FROM app_settings WHERE id = ?1".into(),
                                vec![json!(key)],
                            )
                            .await
                            .map_err(failure)
                    })
                    .unwrap()
                    .receive(),
            )
            .unwrap();
            rows.first().map(|row| {
                serde_json::from_str::<String>(row["value_json"].as_str().unwrap()).unwrap()
            })
        }

        fn shutdown(self) {
            futures::executor::block_on(self.runtime.shutdown()).unwrap();
        }
    }

    #[gpui::test]
    fn a_fresh_profile_shows_the_default_providers(cx: &mut TestAppContext) {
        let fixture = fixture(ProviderKind::Llm, cx);
        fixture.view.read_with(cx, |view, _| {
            assert_eq!(view.current_model(), Some("sonnet"));
        });
        fixture
            .view
            .update(cx, |view, cx| view.select_kind(ProviderKind::Stt, cx));
        fixture.settle(cx);
        fixture.view.read_with(cx, |view, _| {
            assert_eq!(view.current_model(), Some("whisper-small"));
        });
        assert_eq!(fixture.setting("current_llm_provider"), None);
        fixture.shutdown();
    }

    #[gpui::test]
    fn picking_a_claude_code_model_saves_it(cx: &mut TestAppContext) {
        let fixture = fixture(ProviderKind::Llm, cx);
        fixture.pick("opus", cx);
        assert_eq!(
            fixture.setting("current_llm_provider").as_deref(),
            Some(claude_code::PROVIDER)
        );
        assert_eq!(
            fixture.setting("current_llm_model").as_deref(),
            Some("opus")
        );
        fixture.pick("haiku", cx);
        assert_eq!(
            fixture.setting("current_llm_model").as_deref(),
            Some("haiku")
        );
        fixture.shutdown();
    }

    #[gpui::test]
    fn picking_a_downloaded_whisper_model_saves_it(cx: &mut TestAppContext) {
        let fixture = fixture(ProviderKind::Stt, cx);
        fixture.install("whisper-base");
        fixture.view.update(cx, |view, cx| view.refresh(cx));
        fixture.settle(cx);
        fixture.pick("whisper-base", cx);
        assert_eq!(
            fixture.setting("current_stt_provider").as_deref(),
            Some("local_file")
        );
        assert_eq!(
            fixture.setting("current_stt_model").as_deref(),
            Some("whisper-base")
        );
        fixture.shutdown();
    }

    #[gpui::test]
    fn picking_an_undownloaded_model_downloads_it_then_uses_it(cx: &mut TestAppContext) {
        use grail_model_downloader::DownloadStatus;

        let fixture = fixture(ProviderKind::Stt, cx);
        let requested = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = requested.clone();
        let _subscription = cx.update(|cx| {
            cx.subscribe(&fixture.view, move |_, DownloadModel(model), _| {
                recorded.lock().unwrap().push(model.clone())
            })
        });
        fixture
            .view
            .update(cx, |view, cx| view.pick("whisper-tiny".into(), cx));
        assert_eq!(*requested.lock().unwrap(), ["whisper-tiny"]);
        assert_eq!(fixture.setting("current_stt_model"), None);

        fixture
            .on_device
            .lock()
            .unwrap()
            .stt_downloads
            .insert("whisper-tiny".into(), DownloadStatus::Downloading(42));
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        fixture.view.read_with(cx, |view, _| {
            assert_eq!(view.downloading.as_deref(), Some("whisper-tiny"));
            assert_eq!(view.download_percent("whisper-tiny"), Some(42));
        });

        fixture
            .on_device
            .lock()
            .unwrap()
            .stt_downloads
            .insert("whisper-tiny".into(), DownloadStatus::Completed);
        fixture.install("whisper-tiny");
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        fixture.settle(cx);
        assert_eq!(
            fixture.setting("current_stt_model").as_deref(),
            Some("whisper-tiny")
        );
        fixture.shutdown();
    }

    #[gpui::test]
    fn a_model_picked_to_download_is_saved_after_settings_closes(cx: &mut TestAppContext) {
        let mut fixture = fixture(ProviderKind::Stt, cx);
        fixture
            .view
            .update(cx, |view, cx| view.pick("whisper-base-en".into(), cx));
        let services = fixture.services.clone();
        drop(std::mem::replace(
            &mut fixture.view,
            cx.new(|cx| ProviderView::new(services, cx)),
        ));
        fixture.settle(cx);
        fixture.install("whisper-base-en");
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        crate::test_support::wait_until(cx.executor(), "the downloaded model saved", || {
            fixture.setting("current_stt_model").as_deref() == Some("whisper-base-en")
        });
        assert_eq!(
            fixture.setting("current_stt_provider").as_deref(),
            Some("local_file")
        );
        fixture.shutdown();
    }

    #[gpui::test]
    fn a_failed_download_is_reported(cx: &mut TestAppContext) {
        let fixture = fixture(ProviderKind::Stt, cx);
        fixture
            .view
            .update(cx, |view, cx| view.pick("whisper-small-en".into(), cx));
        fixture.view.update(cx, |view, cx| {
            view.download_failed("whisper-small-en", "disk full".into(), cx)
        });
        fixture.view.read_with(cx, |view, _| {
            assert!(view.downloading.is_none());
            assert_eq!(view.status, "disk full");
        });
        fixture.shutdown();
    }
}
