use std::sync::Arc;

use chrono::Utc;
use desktop_runtime::{ServiceError, SessionId};
use gpui::{App, ClipboardItem, Context, Task, Window};
use serde_json::json;

use super::ApplicationView;
use crate::{
    contracts::ProductRoute,
    meeting::capture::Phase,
    platform::tray::{TrayAction, TrayModel, TrayState},
};

const UNTITLED: [&str; 4] = [
    "untitled",
    "untitled event",
    "untitled meeting",
    "untitled note",
];

async fn alert(title: &str, message: &str, buttons: Option<(&str, &str)>) -> bool {
    if crate::platform::os::headless() {
        return false;
    }
    let buttons = match buttons {
        Some((ok, cancel)) => rfd::MessageButtons::OkCancelCustom(ok.into(), cancel.into()),
        None => rfd::MessageButtons::Ok,
    };
    let ok = match &buttons {
        rfd::MessageButtons::OkCancelCustom(ok, _) => Some(ok.clone()),
        _ => None,
    };
    let result = crate::platform::os::message_dialog()
        .set_level(rfd::MessageLevel::Info)
        .set_title(title)
        .set_description(message)
        .set_buttons(buttons)
        .show()
        .await;
    match result {
        rfd::MessageDialogResult::Ok => true,
        rfd::MessageDialogResult::Custom(label) => Some(label) == ok,
        _ => false,
    }
}

#[cfg(debug_assertions)]
fn mark_quit_requested() {
    if std::env::var_os("GRAIL_QUIT_TIMING").is_some() {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |elapsed| elapsed.as_secs_f64() * 1000.0);
        eprintln!("QUIT_TIMING {ms:.1} quit requested");
    }
}

#[derive(Default)]
pub(super) struct Lifecycle {
    recording_title: Option<(SessionId, Option<Arc<str>>)>,
    title_task: Option<Task<()>>,
    quit_confirm: Option<Task<()>>,
    pub(super) quit_hidden: bool,
}

impl ApplicationView {
    pub fn main_window_hidden(&mut self, cx: &mut Context<Self>) {
        if let Some(product) = &self.product {
            product.update(cx, |product, cx| product.cancel_shortcut_capture(cx));
        }
    }

    fn capture_phase(&self) -> Option<(Phase, Option<SessionId>, bool)> {
        let update = self.services.as_ref()?.capture.take_update(u64::MAX);
        Some((update.phase, update.session, update.degraded.is_some()))
    }

    pub(super) fn recording_in_progress(&self) -> bool {
        self.capture_phase()
            .is_some_and(|(phase, ..)| matches!(phase, Phase::Loading | Phase::Listening))
    }

    #[cfg(test)]
    pub(super) fn meeting_live(&self) -> bool {
        self.capture_phase().is_some_and(|(phase, ..)| {
            matches!(phase, Phase::Loading | Phase::Listening | Phase::Finalizing)
        })
    }

    pub fn dock_phase(&self) -> Phase {
        self.capture_phase()
            .map_or(Phase::Idle, |(phase, ..)| phase)
    }

    pub fn tray_model(&self, cx: &App) -> TrayModel {
        let (phase, session, degraded) = self.capture_phase().unwrap_or((Phase::Idle, None, false));
        let recording = matches!(phase, Phase::Loading | Phase::Listening);
        let recording_title = self
            .lifecycle
            .recording_title
            .as_ref()
            .filter(|(id, _)| Some(id) == session.as_ref() && !super::lock::is_gated(cx))
            .and_then(|(_, title)| title.clone());
        let now_ms = Utc::now().timestamp_millis() as f64;
        TrayModel::new(
            &TrayState {
                recording,
                degraded: recording && degraded,
                recording_title,
            },
            now_ms,
        )
    }

    pub fn close_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            if self.drain_timed_out {
                self.force_quit_after_drain(cx);
            }
            return;
        }
        if super::startup::refused(cx) {
            self.request_quit(cx);
            return;
        }
        self.main_window_hidden(cx);
        match crate::platform::windows::hide_main(window, cx) {
            Ok(()) => {
                self.main_window_active = false;
                super::lock::main_hidden(cx);
                self.sync_floating_bar(cx);
            }
            Err(ServiceError::Unsupported(_)) => self.request_quit(cx),
            Err(error) => self.status(&error.to_string(), cx),
        }
    }

    pub(super) fn show_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = crate::platform::windows::show_main(window, cx) {
            tracing::warn!(%error, "Could not show the main window");
        }
        cx.activate(true);
        window.activate_window();
        super::lock::main_shown(cx);
    }

    pub(super) fn confirm_quit_while_recording(&mut self, cx: &mut Context<Self>) {
        if self.lifecycle.quit_confirm.is_some() {
            return;
        }
        if !crate::platform::os::message_dialogs_available() {
            self.request_quit_inner(cx);
            return;
        }
        let title = crate::i18n::t("A recording is in progress", cx);
        let message = crate::i18n::t("Stop recording and quit? What was recorded is saved.", cx);
        let stop = crate::i18n::t("Stop and Quit", cx);
        let keep = crate::i18n::t("Keep Recording", cx);
        self.lifecycle.quit_confirm = Some(cx.spawn(async move |this, cx| {
            let confirmed = alert(title, message, Some((stop, keep))).await;
            let _ = this.update(cx, |this, cx| {
                this.lifecycle.quit_confirm = None;
                if confirmed {
                    this.request_quit_inner(cx);
                }
                this.answer_stopped_quit();
            });
        }));
    }

    pub(super) fn hide_windows_for_quit(&mut self, cx: &mut Context<Self>) {
        self.lifecycle.quit_hidden = true;
        cx.defer(|cx| {
            for window in cx.windows() {
                let _ = window.update(cx, |_, window, cx| {
                    if window.is_fullscreen() {
                        return Ok(());
                    }
                    crate::platform::windows::hide_main(window, cx)
                });
            }
        });
    }

    pub(super) fn show_windows_after_quit_stopped(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.lifecycle.quit_hidden) {
            return;
        }
        self.sync_floating_bar(cx);
        let main = self.window;
        let app = cx.entity();
        cx.defer(move |cx| {
            for window in cx.windows().into_iter().filter(|window| *window != main) {
                let _ = window.update(cx, |_, window, cx| {
                    if let Err(error) = crate::platform::windows::show_main(window, cx) {
                        tracing::warn!(%error, "Could not show a window after quit stopped");
                    }
                    window.activate_window();
                });
            }
            let _ = main.update(cx, |_, window, cx| {
                app.update(cx, |app, cx| app.show_main(window, cx));
            });
        });
    }

    pub(super) fn quit_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(debug_assertions)]
        mark_quit_requested();
        self.request_quit(cx);
        self.answer_stopped_quit();
        if !self.closing && !self.drained {
            self.show_main(window, cx);
        }
    }

    fn answer_stopped_quit(&self) {
        if !self.closing && self.lifecycle.quit_confirm.is_none() {
            crate::native_events::answer_quit_events(false);
        }
    }

    pub(super) fn lifecycle_action(
        &mut self,
        action: TrayAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            TrayAction::Open => self.show_main(window, cx),
            TrayAction::StartMeeting => {
                self.show_main(window, cx);
                if self.writers_paused || self.closing {
                    self.status("Finish pending work before starting capture.", cx);
                } else {
                    self.workspace.update(cx, |view, cx| view.create(true, cx));
                }
            }
            TrayAction::Settings => {
                self.show_main(window, cx);
                self.open_product(ProductRoute::Settings, window, cx);
            }
            TrayAction::Hide => {
                self.main_window_hidden(cx);
                match crate::platform::windows::hide_main(window, cx) {
                    Ok(()) => {
                        self.main_window_active = false;
                        super::lock::main_hidden(cx);
                        self.sync_floating_bar(cx);
                    }
                    Err(error) => self.status(&error.to_string(), cx),
                }
            }
            TrayAction::Quit => self.quit_now(window, cx),
        }
    }

    pub(super) fn show_about(&mut self, cx: &mut Context<Self>) {
        let message = format!(
            "- App Name: Grail\n- App Version: {}\n- SHA:\n  {}",
            crate::platform::package::VERSION,
            env!("GRAIL_GIT_SHA")
        );
        let title = crate::i18n::t("About Grail", cx);
        let copy = crate::i18n::t("Copy", cx);
        let cancel = crate::i18n::t("Cancel", cx);
        cx.spawn(async move |_, cx| {
            if alert(title, &message, Some((copy, cancel))).await {
                cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(message)));
            }
        })
        .detach();
    }

    pub(super) fn sync_recording_title(&mut self, cx: &mut Context<Self>) {
        let session = self
            .capture_phase()
            .filter(|(phase, ..)| matches!(phase, Phase::Loading | Phase::Listening))
            .and_then(|(_, session, _)| session);
        if self.lifecycle.recording_title.as_ref().map(|(id, _)| id) == session.as_ref() {
            return;
        }
        self.lifecycle.title_task = None;
        self.lifecycle.recording_title = session.clone().map(|id| (id, None));
        let Some(session) = session else {
            return;
        };
        let reply = self.runtime.watch_query(
            "SELECT title FROM sessions WHERE id = ?1".into(),
            vec![json!(session.0)],
        );
        self.lifecycle.title_task = Some(cx.spawn(async move |this, cx| {
            let Ok(mut watch) = async { reply?.receive().await }.await else {
                return;
            };
            loop {
                let title = watch
                    .snapshots
                    .borrow_and_update()
                    .rows
                    .first()
                    .and_then(|row| row["title"].as_str())
                    .map(str::trim)
                    .filter(|title| {
                        !title.is_empty() && !UNTITLED.contains(&title.to_lowercase().as_str())
                    })
                    .map(Arc::<str>::from);
                let applied = this.update(cx, |this, _| {
                    if let Some((id, current)) = &mut this.lifecycle.recording_title
                        && *id == session
                    {
                        *current = title;
                    }
                });
                if applied.is_err() || watch.snapshots.changed().await.is_err() {
                    break;
                }
            }
            let _ = watch.unsubscribe().await;
        }));
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use desktop_runtime::CancellationToken;
    use gpui::{AppContext as _, Focusable as _};

    use super::*;

    fn wait_until(
        cx: &mut gpui::TestAppContext,
        mut ready: impl FnMut(&mut gpui::TestAppContext) -> bool,
    ) {
        for _ in 0..2000 {
            cx.run_until_parked();
            if ready(cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("condition did not become true before timeout");
    }

    fn change_title_elsewhere(fixture: &DetachedNoteFixture, title: &'static str) {
        let id = fixture.session_id.0.clone();
        futures::executor::block_on(
            fixture
                .runtime
                .submit(move |services| async move {
                    services
                        .executor
                        .execute(
                            "UPDATE sessions SET title = ? WHERE id = ?".into(),
                            vec![json!(title), json!(id)],
                        )
                        .await
                        .map(|_| ())
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))
                })
                .unwrap()
                .receive(),
        )
        .unwrap();
    }

    fn stored_title(runtime: &desktop_runtime::RuntimeHandle, id: &SessionId) -> String {
        let id = id.0.clone();
        futures::executor::block_on(
            runtime
                .submit(move |services| async move {
                    services
                        .executor
                        .execute(
                            "SELECT title FROM sessions WHERE id = ?".into(),
                            vec![json!(id)],
                        )
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))
                })
                .unwrap()
                .receive(),
        )
        .unwrap()[0]["title"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn detached_note(
        fixture: &DetachedNoteFixture,
        cx: &mut gpui::TestAppContext,
    ) -> gpui::Entity<crate::workspace::NoteView> {
        cx.read(|cx| {
            fixture.app_entity.read(cx).note_windows[&fixture.session_id]
                .read(cx)
                .unwrap()
                .note()
        })
    }

    fn try_edit(
        window: gpui::AnyWindowHandle,
        editor: &gpui::Entity<crate::editor::EditorPane>,
        text: &str,
        cx: &mut gpui::TestAppContext,
    ) -> bool {
        cx.update(|cx| {
            cx.update_window(window, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    gpui::EntityInputHandler::replace_text_in_range(editor, None, text, window, cx);
                    editor.is_dirty()
                })
            })
            .unwrap()
        })
    }

    static QUIT_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct DetachedNoteFixture {
        _quit_guard: std::sync::MutexGuard<'static, ()>,
        _profile: tempfile::TempDir,
        runtime: desktop_runtime::RuntimeHandle,
        main_window: gpui::AnyWindowHandle,
        app_entity: gpui::Entity<ApplicationView>,
        session_id: SessionId,
        main_memo: gpui::Entity<crate::editor::EditorPane>,
        main_summary: gpui::Entity<crate::editor::EditorPane>,
        detached_window: gpui::AnyWindowHandle,
        detached_memo: gpui::Entity<crate::editor::EditorPane>,
        detached_summary: gpui::Entity<crate::editor::EditorPane>,
    }

    fn open_app_with_detached_note(cx: &mut gpui::TestAppContext) -> DetachedNoteFixture {
        let _quit_guard = QUIT_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        crate::platform::os::go_headless();
        cx.executor().allow_parking();
        let profile = tempfile::tempdir().unwrap();
        let (runtime, ready) = crate::runtime_bridge::start(desktop_runtime::Profile {
            database: profile.path().join("library.sqlite"),
        })
        .unwrap();
        let mut state = runtime.state();
        while matches!(
            *state.borrow_and_update(),
            desktop_runtime::RuntimeState::Starting
        ) {
            futures::executor::block_on(state.changed()).unwrap();
        }
        futures::executor::block_on(
            runtime
                .submit(|services| async move {
                    sqlx::query("INSERT INTO app_settings (id, value_json) VALUES (?, 'false')")
                        .bind(crate::product::onboarding::NEEDED_KEY)
                        .execute(services.db.pool())
                        .await
                        .map(|_| ())
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))
                })
                .unwrap()
                .receive(),
        )
        .unwrap();
        let created = futures::executor::block_on(
            runtime
                .create_note("Quit drain note".into())
                .unwrap()
                .receive(),
        )
        .unwrap();
        let session_id = created.summary.id;
        let summary_sid = session_id.0.clone();
        let summary_body = json!({
            "type": "doc",
            "content": [
                {"type": "heading", "attrs": {"level": 1}, "content": [{"type": "text", "text": "Quit drain note"}]},
                {"type": "paragraph", "content": [{"type": "text", "text": "Summary body"}]}
            ]
        })
        .to_string();
        futures::executor::block_on(
            runtime
                .submit(move |services| async move {
                    services
                        .executor
                        .execute(
                            "INSERT INTO session_documents (id, session_id, kind, title, body_format, body, sort_order)
                             VALUES ('quit-summary', ?, 'summary', '', 'prosemirror_json', ?, 0)"
                                .into(),
                            vec![json!(summary_sid), json!(summary_body)],
                        )
                        .await
                        .map(|_| ())
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))
                })
                .unwrap()
                .receive(),
        )
        .unwrap();
        cx.update(crate::ui::theme::UiFonts::init);
        let rt = runtime.clone();
        let root_path = profile.path().to_path_buf();
        let window = cx.add_window(|window, cx| {
            ApplicationView::new(
                rt,
                ready,
                crate::launch::Storage {
                    channel: None,
                    root: root_path.clone(),
                    database_dir: root_path.clone(),
                    pointer: Some(root_path.join("storage.json")),
                },
                window,
                cx,
            )
        });
        let main_window: gpui::AnyWindowHandle = window.into();
        let app_entity = window.update(cx, |_, _, cx| cx.entity()).unwrap();
        wait_until(cx, |cx| {
            cx.executor().advance_clock(Duration::from_millis(5));
            cx.read(|cx| app_entity.read(cx).native_ready())
        });
        let sid = session_id.clone();
        window
            .update(cx, |app, _, cx| {
                app.workspace.update(cx, |workspace, cx| {
                    workspace.open_route(
                        crate::workspace::navigation::Route::Session(sid.clone()),
                        false,
                        cx,
                    );
                    cx.emit(crate::workspace::WorkspaceAction::OpenNoteWindow(sid));
                });
            })
            .unwrap();
        let sid = session_id.clone();
        for _ in 0..2000 {
            cx.executor().advance_clock(Duration::from_millis(5));
            cx.run_until_parked();
            let _ = cx.update(|cx| {
                cx.update_window(main_window, |_, window, cx| window.draw(cx).clear(cx))
            });
            let detached_handle = cx.read(|cx| {
                app_entity
                    .read(cx)
                    .note_windows
                    .get(&sid)
                    .copied()
                    .map(gpui::AnyWindowHandle::from)
            });
            if let Some(detached_window) = detached_handle {
                let _ = cx.update(|cx| {
                    cx.update_window(detached_window, |_, window, cx| window.draw(cx).clear(cx))
                });
            }
            let ready = cx.read(|cx| {
                let app = app_entity.read(cx);
                let note = app.workspace.read(cx).note().read(cx);
                app.editor.as_ref().is_some_and(|e| e.read(cx).is_loaded())
                    && note
                        .summary_editors()
                        .first()
                        .is_some_and(|e| e.read(cx).is_loaded())
                    && app
                        .note_windows
                        .get(&sid)
                        .and_then(|w| w.read(cx).ok())
                        .is_some_and(|w| {
                            w.is_editor_loaded(cx)
                                && w.note()
                                    .read(cx)
                                    .summary_editors()
                                    .first()
                                    .is_some_and(|e| e.read(cx).is_loaded())
                        })
            });
            if ready {
                let (main_memo, main_summary, detached_window, detached_memo, detached_summary) =
                    cx.read(|cx| {
                        let app = app_entity.read(cx);
                        let main_memo = app.editor.clone().unwrap();
                        let main_summary =
                            app.workspace.read(cx).note().read(cx).summary_editors()[0].clone();
                        let note_window = app.note_windows[&session_id];
                        let view = note_window.read(cx).unwrap();
                        let detached_memo = view.editor().unwrap();
                        let detached_summary = view.note().read(cx).summary_editors()[0].clone();
                        (
                            main_memo,
                            main_summary,
                            note_window.into(),
                            detached_memo,
                            detached_summary,
                        )
                    });
                return DetachedNoteFixture {
                    _quit_guard,
                    _profile: profile,
                    runtime,
                    main_window,
                    app_entity,
                    session_id,
                    main_memo,
                    main_summary,
                    detached_window,
                    detached_memo,
                    detached_summary,
                };
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let state = cx.read(|cx| {
            let app = app_entity.read(cx);
            let note = app.workspace.read(cx).note().read(cx);
            format!(
                "native={} product={} lock_known={} lock_locked={} main_editor={:?} note_sid={:?} shown_summary={:?} summaries={} detached={}",
                app.native_ready(),
                app.product.is_some(),
                crate::application::lock::note_lock_known(cx),
                crate::application::lock::app_locked(cx),
                app.editor.as_ref().map(|e| e.read(cx).is_loaded()),
                note.session_id(),
                note.shown_summary(),
                note.summary_editors().len(),
                app.note_windows.contains_key(&sid),
            )
        });
        panic!("detached note setup timed out: {state}");
    }

    struct GatedCapture {
        capture: crate::meeting::capture::CaptureService,
        resolver_started_rx: futures::channel::oneshot::Receiver<()>,
        resolver_release_tx: Option<futures::channel::oneshot::Sender<()>>,
    }

    fn install_gated_capture(
        fixture: &DetachedNoteFixture,
        cx: &mut gpui::TestAppContext,
    ) -> GatedCapture {
        use std::sync::Mutex;

        use futures::channel::oneshot;

        let (started_tx, started_rx) = oneshot::channel::<()>();
        let (release_tx, release_rx) = oneshot::channel::<()>();
        let started_tx = Arc::new(Mutex::new(Some(started_tx)));
        let release_rx = Arc::new(Mutex::new(Some(release_rx)));
        let resolver: crate::meeting::capture::StartResolver = Arc::new(move |_| {
            let started = started_tx.clone();
            let release = release_rx.clone();
            Box::pin(async move {
                let tx = started.lock().unwrap().take();
                if let Some(tx) = tx {
                    let _ = tx.send(());
                }
                let rx = release.lock().unwrap().take();
                if let Some(rx) = rx {
                    let _ = rx.await;
                }
                Err(ServiceError::Cancelled)
            })
        });
        let storage = Arc::new(super::super::ProfileStorage {
            root: fixture._profile.path().to_path_buf(),
            vault: fixture._profile.path().to_path_buf(),
        });
        let capture = crate::meeting::capture::CaptureService::spawn(
            fixture.runtime.clone(),
            Arc::new(grail_audio_mock::MockAudio::new(1)),
            storage,
            resolver,
        )
        .unwrap();
        cx.update(|cx| {
            fixture.app_entity.update(cx, |app, _| {
                app.services.as_mut().unwrap().capture = capture.clone();
            });
            cx.global_mut::<crate::meeting::MeetingServices>().capture = capture.clone();
        });
        let mut ready_rx = capture.devices().unwrap();
        wait_until(cx, |_| ready_rx.try_recv().is_ok());
        GatedCapture {
            capture,
            resolver_started_rx: started_rx,
            resolver_release_tx: Some(release_tx),
        }
    }

    #[gpui::test]
    fn settings_requested_before_native_ready_opens_section_unless_dismissed(
        cx: &mut gpui::TestAppContext,
    ) {
        crate::platform::os::go_headless();
        cx.executor().allow_parking();
        cx.update(crate::ui::theme::UiFonts::init);

        let start_app = |cx: &mut gpui::TestAppContext| {
            let profile = tempfile::tempdir().unwrap();
            let (runtime, ready) = crate::runtime_bridge::start(desktop_runtime::Profile {
                database: profile.path().join("library.sqlite"),
            })
            .unwrap();
            let mut state = runtime.state();
            while matches!(
                *state.borrow_and_update(),
                desktop_runtime::RuntimeState::Starting
            ) {
                futures::executor::block_on(state.changed()).unwrap();
            }
            futures::executor::block_on(
                runtime
                    .submit(|services| async move {
                        sqlx::query("INSERT INTO app_settings (id, value_json) VALUES (?, 'false')")
                            .bind(crate::product::onboarding::NEEDED_KEY)
                            .execute(services.db.pool())
                            .await
                            .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
                        let pinned = crate::workspace::pins::encode(&[
                            crate::workspace::navigation::Route::settings("general"),
                            crate::workspace::navigation::Route::Templates,
                        ])
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
                        sqlx::query(
                            "INSERT INTO app_settings (id, value_json) VALUES ('gpui_pinned_tabs', ?)",
                        )
                        .bind(pinned)
                        .execute(services.db.pool())
                        .await
                        .map(|_| ())
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))
                    })
                    .unwrap()
                    .receive(),
            )
            .unwrap();
            let rt = runtime.clone();
            let root_path = profile.path().to_path_buf();
            let window = cx.add_window(|window, cx| {
                ApplicationView::new(
                    rt,
                    ready,
                    crate::launch::Storage {
                        channel: None,
                        root: root_path.clone(),
                        database_dir: root_path.clone(),
                        pointer: Some(root_path.join("storage.json")),
                    },
                    window,
                    cx,
                )
            });
            let app = window.update(cx, |_, _, cx| cx.entity()).unwrap();
            (profile, runtime, window, app)
        };

        {
            let _quit_guard = QUIT_TEST_LOCK
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let (_profile, runtime, window, app) = start_app(cx);
            let main_window: gpui::AnyWindowHandle = window.into();
            cx.update(|cx| {
                app.update(cx, |app, cx| {
                    assert!(!app.native_ready());
                    app.workspace.update(cx, |workspace, cx| {
                        workspace.open_route(
                            crate::workspace::navigation::Route::settings("ai"),
                            false,
                            cx,
                        );
                    });
                });
            });
            cx.read(|cx| {
                let app = app.read(cx);
                assert!(app.product.is_none());
                assert!(app.pending_product.is_some());
            });
            wait_until(cx, |cx| {
                cx.executor().advance_clock(Duration::from_millis(5));
                cx.read(|cx| {
                    let app = app.read(cx);
                    app.pins_revision.is_some() && app.native_ready() && app.product.is_some()
                })
            });
            cx.read(|cx| {
                let app = app.read(cx);
                let product = app.product.as_ref().unwrap().read(cx);
                assert_eq!(product.active_section(), "transcription");
                assert_eq!(
                    app.workspace.read(cx).current_route(),
                    crate::workspace::navigation::Route::settings("ai")
                );
            });
            let _ = cx
                .update(|cx| cx.update_window(main_window, |_, window, _| window.remove_window()));
            let _ = futures::executor::block_on(runtime.shutdown());
        }

        {
            let _quit_guard = QUIT_TEST_LOCK
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let (_profile, runtime, window, app) = start_app(cx);
            let main_window: gpui::AnyWindowHandle = window.into();
            cx.update(|cx| {
                app.update(cx, |app, cx| {
                    assert!(!app.native_ready());
                    app.workspace.update(cx, |workspace, cx| {
                        workspace.open_route(
                            crate::workspace::navigation::Route::settings("ai"),
                            false,
                            cx,
                        );
                    });
                });
            });
            cx.read(|cx| {
                assert!(app.read(cx).pending_product.is_some());
            });
            let _ = cx.update(|cx| {
                cx.update_window(main_window, |_, window, cx| {
                    let workspace = app.read(cx).workspace.clone();
                    workspace.update(cx, |workspace, cx| {
                        workspace.dismiss_overlay(
                            &gpui::KeyDownEvent {
                                keystroke: gpui::Keystroke::parse("escape").unwrap(),
                                is_held: false,
                                prefer_character_input: false,
                            },
                            window,
                            cx,
                        );
                    });
                })
            });
            cx.read(|cx| {
                let app = app.read(cx);
                assert!(!app.native_ready());
                assert_eq!(
                    app.workspace.read(cx).current_route(),
                    crate::workspace::navigation::Route::Home
                );
                assert!(app.pending_product.is_none());
            });
            wait_until(cx, |cx| {
                cx.executor().advance_clock(Duration::from_millis(5));
                cx.read(|cx| app.read(cx).native_ready())
            });
            cx.run_until_parked();
            cx.read(|cx| {
                assert!(app.read(cx).product.is_none());
            });
            let _ = cx
                .update(|cx| cx.update_window(main_window, |_, window, _| window.remove_window()));
            let _ = futures::executor::block_on(runtime.shutdown());
        }

        {
            let _quit_guard = QUIT_TEST_LOCK
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let (_profile, runtime, window, app) = start_app(cx);
            let main_window: gpui::AnyWindowHandle = window.into();
            let _ = cx.update(|cx| {
                cx.update_window(main_window, |_, window, cx| {
                    app.update(cx, |app, cx| {
                        assert!(!app.native_ready());
                        app.open_product(crate::contracts::ProductRoute::Settings, window, cx);
                        assert!(app.pending_product.is_some());
                        app.workspace.update(cx, |workspace, cx| {
                            workspace.open_route(
                                crate::workspace::navigation::Route::Templates,
                                false,
                                cx,
                            );
                        });
                    });
                })
            });
            cx.read(|cx| {
                assert!(app.read(cx).pending_product.is_none());
            });
            wait_until(cx, |cx| {
                cx.executor().advance_clock(Duration::from_millis(5));
                cx.read(|cx| app.read(cx).native_ready())
            });
            cx.run_until_parked();
            cx.read(|cx| {
                assert!(app.read(cx).product.is_none());
                assert_eq!(
                    app.read(cx).workspace.read(cx).current_route(),
                    crate::workspace::navigation::Route::Templates
                );
            });
            let _ = cx
                .update(|cx| cx.update_window(main_window, |_, window, _| window.remove_window()));
            let _ = futures::executor::block_on(runtime.shutdown());
        }

        let retry_shown = |window: gpui::AnyWindowHandle, cx: &mut gpui::TestAppContext| {
            let mut visual = gpui::VisualTestContext::from_window(window, cx);
            visual.update(|window, cx| window.draw(cx).clear(cx));
            visual.run_until_parked();
            visual.debug_bounds("native-startup-retry").is_some()
        };

        {
            let _quit_guard = QUIT_TEST_LOCK
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let (release, held) = futures::channel::oneshot::channel();
            cx.update(|cx| {
                cx.set_global(crate::application::HeldStartup(std::sync::Mutex::new(
                    Some(held),
                )))
            });
            let (_profile, runtime, window, app) = start_app(cx);
            wait_until(cx, |cx| {
                cx.read(|cx| !crate::application::lock::is_gated(cx))
            });
            let main_window: gpui::AnyWindowHandle = window.into();
            cx.update(|cx| {
                app.update(cx, |app, cx| {
                    app.workspace.update(cx, |workspace, cx| {
                        workspace.open_route(
                            crate::workspace::navigation::Route::settings("ai"),
                            false,
                            cx,
                        );
                    });
                });
            });
            assert!(!retry_shown(main_window, cx));
            release
                .send(Err(ServiceError::Failed("disk is full".into())))
                .unwrap();
            wait_until(cx, |cx| cx.read(|cx| app.read(cx).startup_error.is_some()));
            cx.read(|cx| {
                let app = app.read(cx);
                assert!(!app.native_ready());
                assert!(app.product.is_none());
            });
            assert!(retry_shown(main_window, cx));
            let retry_focused = cx
                .update(|cx| {
                    cx.update_window(main_window, |_, window, cx| {
                        app.read(cx)
                            .workspace
                            .read(cx)
                            .startup_retry
                            .is_focused(window)
                    })
                })
                .unwrap();
            assert!(retry_focused, "keyboard users land on Retry");
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            retry_shown(main_window, cx);
            assert!(
                !cx.read(|cx| crate::application::toasts::is_showing("missing-stt", cx)),
                "setup nudges don't bury the startup error"
            );
            let _ = cx
                .update(|cx| cx.update_window(main_window, |_, window, _| window.remove_window()));
            let _ = futures::executor::block_on(runtime.shutdown());
        }

        {
            let _quit_guard = QUIT_TEST_LOCK
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let (release, held) = futures::channel::oneshot::channel();
            cx.update(|cx| {
                cx.set_global(crate::application::HeldStartup(std::sync::Mutex::new(
                    Some(held),
                )))
            });
            let (_profile, runtime, window, app) = start_app(cx);
            wait_until(cx, |cx| {
                cx.read(|cx| !crate::application::lock::is_gated(cx))
            });
            let main_window: gpui::AnyWindowHandle = window.into();
            cx.update(|cx| {
                app.update(cx, |app, cx| {
                    app.workspace.update(cx, |workspace, cx| {
                        workspace.open_route(
                            crate::workspace::navigation::Route::settings("ai"),
                            false,
                            cx,
                        );
                    });
                });
            });
            cx.run_until_parked();
            cx.executor()
                .advance_clock(crate::application::NATIVE_STARTUP_TIMEOUT);
            wait_until(cx, |cx| cx.read(|cx| app.read(cx).startup_error.is_some()));
            assert!(retry_shown(main_window, cx));
            assert!(cx.read(|cx| {
                crate::application::toasts::is_showing(crate::application::STARTUP_FAILED_TOAST, cx)
            }));
            release.send(Ok(())).unwrap();
            wait_until(cx, |cx| {
                cx.executor().advance_clock(Duration::from_millis(5));
                cx.read(|cx| {
                    let app = app.read(cx);
                    app.native_ready() && app.product.is_some()
                })
            });
            cx.read(|cx| {
                let app = app.read(cx);
                assert!(app.startup_error.is_none());
                assert!(!crate::application::toasts::is_showing(
                    crate::application::STARTUP_FAILED_TOAST,
                    cx
                ));
                let product = app.product.as_ref().unwrap().read(cx);
                assert_eq!(product.active_section(), "transcription");
            });
            let _ = cx
                .update(|cx| cx.update_window(main_window, |_, window, _| window.remove_window()));
            let _ = futures::executor::block_on(runtime.shutdown());
        }
    }

    #[gpui::test]
    fn floating_bar_hides_while_main_window_is_active_and_reopens_on_deactivate(
        cx: &mut gpui::TestAppContext,
    ) {
        let fixture = open_app_with_detached_note(cx);
        let activate = |window: gpui::AnyWindowHandle, cx: &mut gpui::TestAppContext| {
            let _ = cx.update(|cx| cx.update_window(window, |_, win, _| win.activate_window()));
            cx.run_until_parked();
        };

        activate(fixture.main_window, cx);
        cx.read(|cx| assert!(fixture.app_entity.read(cx).main_window_active));

        cx.update(|cx| {
            let live = fixture.app_entity.read(cx).meeting_host.live().clone();
            live.update(cx, |state, cx| {
                state.set(
                    Some(crate::meeting::live::LiveMeeting::new(
                        fixture.session_id.clone(),
                        crate::meeting::live::SessionMode::Active,
                    )),
                    cx,
                );
            });
        });
        cx.run_until_parked();
        cx.read(|cx| assert!(!fixture.app_entity.read(cx).meeting_host.floating_open()));

        let closed = std::rc::Rc::new(std::cell::Cell::new(false));
        let _subscription = cx.update(|cx| {
            let closed = closed.clone();
            cx.on_window_closed(move |_, _| closed.set(true))
        });
        cx.update(|cx| {
            for window in [fixture.detached_window, fixture.main_window] {
                cx.update_window(window, |_, window, _| window.activate_window())
                    .unwrap();
            }
        });
        cx.run_until_parked();
        assert!(!closed.get(), "a stale blur must not flash a floating bar");
        cx.read(|cx| assert!(!fixture.app_entity.read(cx).meeting_host.floating_open()));

        activate(fixture.detached_window, cx);
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            assert!(!app.main_window_active);
            assert!(app.meeting_host.floating_open());
            assert_eq!(app.meeting_host.floating_expanded(cx), Some(false));
        });

        cx.update(|cx| {
            fixture.app_entity.update(cx, |app, cx| {
                app.meeting_host.set_floating_expanded(true, cx)
            });
        });
        cx.run_until_parked();
        let (expanded_bounds, expected_display_id) = cx.update(|cx| {
            let expanded = fixture
                .app_entity
                .read(cx)
                .meeting_host
                .floating_expanded(cx);
            assert_eq!(expanded, Some(true));
            let bounds = fixture
                .app_entity
                .update(cx, |app, cx| app.meeting_host.floating_bounds(cx))
                .expect("floating bounds while open");
            let display_id = fixture
                .app_entity
                .update(cx, |app, cx| app.meeting_host.floating_display_id(cx));
            (bounds, display_id)
        });

        activate(fixture.main_window, cx);
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            assert!(app.main_window_active);
            assert!(!app.meeting_host.floating_open());
        });

        activate(fixture.detached_window, cx);
        cx.update(|cx| {
            let (main_active, open, expanded) = {
                let app = fixture.app_entity.read(cx);
                (
                    app.main_window_active,
                    app.meeting_host.floating_open(),
                    app.meeting_host.floating_expanded(cx),
                )
            };
            assert!(!main_active);
            assert!(open);
            assert_eq!(expanded, Some(true));
            let bounds = fixture
                .app_entity
                .update(cx, |app, cx| app.meeting_host.floating_bounds(cx));
            let display_id = fixture
                .app_entity
                .update(cx, |app, cx| app.meeting_host.floating_display_id(cx));
            assert_eq!(bounds, Some(expanded_bounds));
            assert_eq!(display_id, expected_display_id);
        });

        activate(fixture.main_window, cx);
        cx.update(|cx| {
            let session = fixture.session_id.clone();
            fixture.app_entity.update(cx, |app, _| {
                app.meeting_host.save_floating_for_test(
                    session,
                    Some(gpui::DisplayId::new(u64::MAX)),
                    gpui::point(gpui::px(9999.), gpui::px(9999.)),
                    true,
                );
            });
        });

        activate(fixture.detached_window, cx);
        cx.update(|cx| {
            let bounds = fixture
                .app_entity
                .update(cx, |app, cx| app.meeting_host.floating_bounds(cx))
                .expect("reopened on default display");
            assert_ne!(bounds.origin, gpui::point(gpui::px(9999.), gpui::px(9999.)));
            assert_eq!(
                fixture
                    .app_entity
                    .read(cx)
                    .meeting_host
                    .floating_expanded(cx),
                Some(true)
            );
        });

        activate(fixture.main_window, cx);
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            assert!(app.main_window_active);
            assert!(!app.meeting_host.floating_open());
        });

        cx.update(|cx| {
            let workspace = fixture.app_entity.read(cx).workspace.clone();
            workspace.update(cx, |_, cx| {
                cx.emit(crate::workspace::WorkspaceAction::OpenFloatingPanel);
            });
        });
        cx.run_until_parked();
        cx.read(|cx| assert!(fixture.app_entity.read(cx).meeting_host.floating_open()));

        activate(fixture.main_window, cx);
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            assert!(app.main_window_active);
            assert!(!app.meeting_host.floating_open());
        });

        let _ = cx.update(|cx| {
            let _ = cx.update_window(fixture.detached_window, |_, win, _| win.remove_window());
            cx.update_window(fixture.main_window, |_, win, _| win.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn capture_stop_runs_auto_summary_after_standalone_close(cx: &mut gpui::TestAppContext) {
        use std::sync::{
            Mutex,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        };

        use futures::{SinkExt, StreamExt, channel::oneshot};

        struct AbortOnDrop(tokio::task::JoinHandle<()>);
        impl Drop for AbortOnDrop {
            fn drop(&mut self) {
                self.0.abort();
            }
        }

        let _capture_lock =
            futures::executor::block_on(crate::meeting::capture::CAPTURE_TEST_LOCK.lock());
        let fixture = open_app_with_detached_note(cx);
        let closing_session = SessionId("closing-eligible-session".into());
        let finalized_sentence = "We agreed to ship the pricing update next Tuesday after legal and finance finish signing off on every enterprise billing clause across all regions and notify customers immediately after launch.";
        let closing_transcript = json!(
            finalized_sentence
                .split(' ')
                .enumerate()
                .map(|(index, word)| {
                    let start = (index as i64) * 200;
                    json!({
                        "id": format!("w-{index}"),
                        "text": word,
                        "start_ms": start,
                        "end_ms": start + 150,
                        "channel": 0
                    })
                })
                .collect::<Vec<_>>()
        )
        .to_string();

        let audio_received = Arc::new(AtomicBool::new(false));
        let audio_received_ws = audio_received.clone();
        let (heard, heard_audio) = std::sync::mpsc::channel();
        let finalized_sent = Arc::new(AtomicBool::new(false));
        let finalized_sent_ws = finalized_sent.clone();
        let closing_sid = closing_session.clone();

        let (stt_url, _stt_task) = futures::executor::block_on(
            fixture
                .runtime
                .service(move |services| async move {
                    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
                    let stt_url = format!("http://{}", listener.local_addr().unwrap());
                    let stt_task = tokio::spawn(async move {
                        while let Ok((stream, _)) = listener.accept().await {
                            let audio_received = audio_received_ws.clone();
                            let heard = heard.clone();
                            let finalized_sent = finalized_sent_ws.clone();
                            tokio::spawn(async move {
                                let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await
                                else {
                                    return;
                                };
                                let mut sent_initial = false;
                                while let Some(Ok(message)) = socket.next().await {
                                    if message.is_binary() && !sent_initial {
                                        sent_initial = true;
                                        audio_received.store(true, Ordering::SeqCst);
                                        let initial = json!({
                                            "type": "Results",
                                            "start": 0.0,
                                            "duration": 1.0,
                                            "is_final": true,
                                            "speech_final": true,
                                            "from_finalize": false,
                                            "channel_index": [0, 2],
                                            "channel": {
                                                "alternatives": [{
                                                    "transcript": "Opening remarks",
                                                    "confidence": 1.0,
                                                    "words": [
                                                        {"word": "Opening", "start": 0.0, "end": 0.4, "confidence": 1.0, "speaker": 0},
                                                        {"word": "remarks", "start": 0.4, "end": 1.0, "confidence": 1.0, "speaker": 0}
                                                    ]
                                                }]
                                            },
                                            "metadata": {
                                                "request_id": "fixture",
                                                "model_uuid": "fixture",
                                                "model_info": {"name": "fixture", "version": "1", "arch": "test"}
                                            }
                                        });
                                        let _ = socket
                                            .send(tokio_tungstenite::tungstenite::Message::Text(
                                                initial.to_string().into(),
                                            ))
                                            .await;
                                        let _ = heard.send(());
                                    }
                                    if message
                                        .to_text()
                                        .is_ok_and(|text| text.contains("Finalize"))
                                    {
                                        if !finalized_sent.swap(true, Ordering::SeqCst) {
                                            let words: Vec<_> = finalized_sentence
                                                .split(' ')
                                                .enumerate()
                                                .map(|(index, word)| {
                                                    let start = 2.0 + (index as f64) * 0.2;
                                                    json!({
                                                        "word": word,
                                                        "start": start,
                                                        "end": start + 0.15,
                                                        "confidence": 1.0,
                                                        "speaker": 0
                                                    })
                                                })
                                                .collect();
                                            let duration = (words.len() as f64) * 0.2;
                                            let finalized = json!({
                                                "type": "Results",
                                                "start": 2.0,
                                                "duration": duration,
                                                "is_final": true,
                                                "speech_final": true,
                                                "from_finalize": false,
                                                "channel_index": [0, 2],
                                                "channel": {
                                                    "alternatives": [{
                                                        "transcript": finalized_sentence,
                                                        "confidence": 1.0,
                                                        "words": words
                                                    }]
                                                },
                                                "metadata": {
                                                    "request_id": "fixture",
                                                    "model_uuid": "fixture",
                                                    "model_info": {"name": "fixture", "version": "1", "arch": "test"}
                                                }
                                            });
                                            let _ = socket
                                                .send(tokio_tungstenite::tungstenite::Message::Text(
                                                    finalized.to_string().into(),
                                                ))
                                                .await;
                                        }
                                        for channel in 0..2 {
                                            let flush = json!({
                                                "type": "Results",
                                                "start": 10.0,
                                                "duration": 0.0,
                                                "is_final": true,
                                                "speech_final": true,
                                                "from_finalize": true,
                                                "channel_index": [channel, 2],
                                                "channel": {
                                                    "alternatives": [{
                                                        "transcript": "",
                                                        "confidence": 1.0,
                                                        "words": []
                                                    }]
                                                },
                                                "metadata": {
                                                    "request_id": "fixture",
                                                    "model_uuid": "fixture",
                                                    "model_info": {"name": "fixture", "version": "1", "arch": "test"}
                                                }
                                            });
                                            let _ = socket
                                                .send(tokio_tungstenite::tungstenite::Message::Text(
                                                    flush.to_string().into(),
                                                ))
                                                .await;
                                        }
                                    }
                                    if message.is_close() {
                                        break;
                                    }
                                }
                            });
                        }
                    });

                    services
                        .executor
                        .execute(
                            "DELETE FROM session_documents WHERE id = 'quit-summary'".into(),
                            vec![],
                        )
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
                    services
                        .executor
                        .execute(
                            "INSERT INTO sessions (id, title) VALUES (?, 'Closing eligible note')"
                                .into(),
                            vec![json!(closing_sid)],
                        )
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
                    services
                        .executor
                        .execute(
                            "INSERT INTO transcripts (id, session_id, words_json) VALUES ('t-closing', ?, ?)"
                                .into(),
                            vec![json!(closing_sid), json!(closing_transcript)],
                        )
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
                    services
                        .executor
                        .execute(
                            "INSERT OR REPLACE INTO app_settings (id, value_json)
                             VALUES ('current_llm_provider', '\"claude_code\"'),
                                    ('current_llm_model', '\"sonnet\"'),
                                    ('current_stt_provider', '\"local_file\"'),
                                    ('current_stt_model', '\"whisper-small\"'),
                                    ('spoken_languages', '[\"en\"]'),
                                    ('audio_retention', '\"none\"')"
                                .into(),
                            vec![],
                        )
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
                    Ok((stt_url, AbortOnDrop(stt_task)))
                })
                .unwrap()
                .receive(),
        )
        .unwrap();

        let provider_services = crate::meeting::config::ProviderServices {
            runtime: fixture.runtime.clone(),
            local: Arc::new(move |_| {
                let url = stt_url.clone();
                Box::pin(async move { Ok(url) })
            }),
            on_device: Arc::new(|| Box::pin(async { Default::default() })),
        };
        let storage = Arc::new(super::super::ProfileStorage {
            root: fixture._profile.path().to_path_buf(),
            vault: fixture._profile.path().to_path_buf(),
        });
        let capture = crate::meeting::capture::CaptureService::spawn(
            fixture.runtime.clone(),
            Arc::new(grail_audio_mock::MockAudio::new(1)),
            storage,
            provider_services.start_resolver(),
        )
        .unwrap();
        let mut ready_rx = capture.devices().unwrap();
        wait_until(cx, |_| ready_rx.try_recv().is_ok());

        struct ControlledProvider {
            calls: Arc<AtomicUsize>,
            prompts: Arc<Mutex<Vec<String>>>,
            started: Mutex<Option<oneshot::Sender<()>>>,
            release: Mutex<Option<oneshot::Receiver<()>>>,
        }
        impl crate::meeting::ai::ProviderAdapter for ControlledProvider {
            fn stream(
                &self,
                request: crate::meeting::ai::Request,
            ) -> futures::future::BoxFuture<
                'static,
                desktop_runtime::Result<
                    futures::stream::BoxStream<
                        'static,
                        desktop_runtime::Result<crate::meeting::ai::ProviderEvent>,
                    >,
                >,
            > {
                self.calls.fetch_add(1, Ordering::SeqCst);
                let prompt = request
                    .messages
                    .iter()
                    .flat_map(|message| message.parts.iter())
                    .filter_map(|part| match part {
                        crate::meeting::ai::Part::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                self.prompts.lock().unwrap().push(prompt);
                let started = self.started.lock().unwrap().take();
                let release = self.release.lock().unwrap().take();
                Box::pin(async move {
                    let first = futures::stream::once(async move {
                        if let Some(tx) = started {
                            let _ = tx.send(());
                        }
                        Ok(crate::meeting::ai::ProviderEvent::Text(
                            "# Summary\n\n".into(),
                        ))
                    });
                    let second = futures::stream::once(async move {
                        if let Some(rx) = release {
                            let _ = rx.await;
                        }
                        Ok(crate::meeting::ai::ProviderEvent::Text(
                            "- Key decision after closing standalone window".into(),
                        ))
                    });
                    Ok(first.chain(second).boxed())
                })
            }
        }

        let provider_calls = Arc::new(AtomicUsize::new(0));
        let captured_prompts = Arc::new(Mutex::new(Vec::new()));
        let (started_tx, mut started_rx) = oneshot::channel::<()>();
        let (release_tx, release_rx) = oneshot::channel::<()>();
        let provider: Arc<dyn crate::meeting::ai::ProviderAdapter> = Arc::new(ControlledProvider {
            calls: provider_calls.clone(),
            prompts: captured_prompts.clone(),
            started: Mutex::new(Some(started_tx)),
            release: Mutex::new(Some(release_rx)),
        });
        let transcribed_events = Arc::new(Mutex::new(Vec::<SessionId>::new()));
        let transcribed_events_sub = transcribed_events.clone();
        let capture_for_ai = capture.clone();
        let _uploads_sub = cx.update(|cx| {
            fixture.app_entity.update(cx, |app, _| {
                app.services.as_mut().unwrap().capture = capture.clone();
            });
            cx.global_mut::<crate::meeting::MeetingServices>().capture = capture.clone();
            let ai = Arc::new(
                crate::meeting::ai::AiServices::new(
                    fixture.runtime.clone(),
                    Arc::new(move |_| {
                        let provider = provider.clone();
                        Box::pin(async move { Ok(provider) })
                    }),
                    Arc::new(move |session| capture_for_ai.is_active(session)),
                )
                .unwrap(),
            );
            cx.set_global(crate::meeting::ai_view::AiViewServices { ai });
            let uploads = crate::meeting::upload::Uploads::global(cx);
            cx.subscribe(&uploads, move |_, event, _| {
                if let crate::meeting::upload::UploadEvent::Transcribed(session) = event {
                    transcribed_events_sub.lock().unwrap().push(session.clone());
                }
            })
        });

        let ended = crate::meeting::capture::CaptureEvent::Ended {
            session: closing_session.clone(),
            setup: None,
            background: false,
            outcome: Ok(None),
        };
        fixture.app_entity.update(cx, |app, cx| {
            app.closing = true;
            app.capture_event(&ended, cx);
            app.closing = false;
        });
        for _ in 0..20 {
            cx.executor().advance_clock(Duration::from_millis(5));
            cx.run_until_parked();
        }
        assert!(
            transcribed_events.lock().unwrap().is_empty(),
            "closing must suppress capture_transcribed before any subscriber can claim it"
        );
        assert!(cx.read(|cx| {
            crate::workspace::SummaryJobs::try_global(cx)
                .is_none_or(|jobs| !jobs.read(cx).has_job(&closing_session))
        }));
        assert_eq!(provider_calls.load(Ordering::SeqCst), 0);

        let mut start_rx = capture.start(fixture.session_id.clone()).unwrap();
        wait_until(cx, |cx| {
            fixture.app_entity.update(cx, |app, cx| app.native_tick(cx));
            matches!(start_rx.try_recv(), Ok(Ok(())))
        });
        let store = crate::meeting::store::TranscriptStore(fixture.runtime.clone());
        let live_mode =
            |cx: &gpui::App| crate::meeting::live::LiveState::mode(cx, &fixture.session_id);
        heard_audio
            .recv_timeout(Duration::from_secs(120))
            .expect("the mock STT never heard the capture's audio");
        let mut live_ready = false;
        for _ in 0..1000 {
            cx.run_until_parked();
            fixture.app_entity.update(cx, |app, cx| app.native_tick(cx));
            let update = capture.take_update(u64::MAX);
            assert_ne!(
                update.phase,
                crate::meeting::capture::Phase::Failed,
                "capture failed while listening: {:?}",
                update.error
            );
            if audio_received.load(Ordering::SeqCst)
                && update.phase == crate::meeting::capture::Phase::Listening
                && cx.read(|cx| live_mode(cx) == crate::meeting::live::SessionMode::Active)
                && futures::executor::block_on(
                    store
                        .load(fixture.session_id.clone(), CancellationToken::new())
                        .unwrap()
                        .receive(),
                )
                .is_ok_and(|loaded| {
                    loaded.transcripts.iter().any(|transcript| {
                        transcript
                            .words
                            .iter()
                            .any(|word| word.text.trim() == "Opening")
                    })
                })
            {
                live_ready = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            live_ready,
            "capture did not reach live listening with journaled initial words: audio_received={}, phase={:?}, error={:?}, live_mode={:?}, loaded={:?}",
            audio_received.load(Ordering::SeqCst),
            capture.take_update(u64::MAX).phase,
            capture.take_update(u64::MAX).error,
            cx.read(live_mode),
            futures::executor::block_on(
                store
                    .load(fixture.session_id.clone(), CancellationToken::new())
                    .unwrap()
                    .receive()
            )
            .map(|l| l
                .transcripts
                .into_iter()
                .map(|t| t.words.into_iter().map(|w| w.text).collect::<Vec<_>>())
                .collect::<Vec<_>>())
        );
        assert!(transcribed_events.lock().unwrap().is_empty());
        assert_eq!(provider_calls.load(Ordering::SeqCst), 0);
        assert!(!finalized_sent.load(Ordering::SeqCst));

        let mut stop_rx = capture.stop().unwrap();
        wait_until(cx, |cx| {
            fixture.app_entity.update(cx, |app, cx| app.native_tick(cx));
            matches!(stop_rx.try_recv(), Ok(Ok(())))
        });
        wait_until(cx, |cx| {
            cx.executor().advance_clock(Duration::from_millis(5));
            fixture.app_entity.update(cx, |app, cx| app.native_tick(cx));
            let update = capture.take_update(u64::MAX);
            assert_ne!(
                update.phase,
                crate::meeting::capture::Phase::Failed,
                "capture failed while finalizing: {:?}",
                update.error
            );
            started_rx.try_recv().ok().flatten().is_some()
        });
        assert!(finalized_sent.load(Ordering::SeqCst));
        assert_eq!(
            transcribed_events.lock().unwrap().as_slice(),
            std::slice::from_ref(&fixture.session_id)
        );
        assert_eq!(provider_calls.load(Ordering::SeqCst), 1);
        assert!(
            captured_prompts
                .lock()
                .unwrap()
                .iter()
                .any(|prompt| prompt.contains("enterprise billing clause across all regions")),
            "auto-summary must read the final transcript persisted during capture stop finalization"
        );
        let ended_rows = futures::executor::block_on(
            fixture
                .runtime
                .read(CancellationToken::new(), {
                    let sid = fixture.session_id.clone();
                    move |services| async move {
                        services
                            .executor
                            .execute(
                                "SELECT ended_at_ms FROM transcripts WHERE session_id = ? AND deleted_at IS NULL"
                                    .into(),
                                vec![json!(sid)],
                            )
                            .await
                            .map_err(|error| ServiceError::Failed(error.to_string().into()))
                    }
                })
                .unwrap()
                .receive(),
        )
        .unwrap();
        assert!(
            ended_rows
                .iter()
                .any(|row| row["ended_at_ms"].as_i64().is_some()),
            "transcript must be finalized before auto-summary starts"
        );

        let _ = cx.update(|cx| {
            cx.update_window(fixture.detached_window, |_, win, _| win.remove_window())
        });
        wait_until(cx, |cx| {
            cx.read(|cx| {
                fixture
                    .detached_window
                    .downcast::<crate::note_window::NoteWindow>()
                    .is_none_or(|w| w.read(cx).is_err())
            })
        });

        let _ = release_tx.send(());
        wait_until(cx, |cx| {
            cx.executor().advance_clock(Duration::from_millis(5));
            let sid = fixture.session_id.clone();
            futures::executor::block_on(
                fixture
                    .runtime
                    .read(CancellationToken::new(), move |services| async move {
                        services
                            .executor
                            .execute(
                                "SELECT body FROM session_documents
                                 WHERE session_id = ? AND kind IN ('summary', 'template_output') AND deleted_at IS NULL"
                                    .into(),
                                vec![json!(sid)],
                            )
                            .await
                            .map_err(|error| ServiceError::Failed(error.to_string().into()))
                    })
                    .unwrap()
                    .receive(),
            )
            .is_ok_and(|rows| {
                rows.iter().any(|row| {
                    row["body"]
                        .as_str()
                        .is_some_and(|body| body.contains("Key decision after closing standalone window"))
                })
            })
        });

        let _ =
            cx.update(|cx| cx.update_window(fixture.main_window, |_, win, _| win.remove_window()));
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn a_failed_recording_without_transcription_drops_its_audio_saved_notice(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::meeting::{capture::CaptureEvent, config::Setup};

        let fixture = open_app_with_detached_note(cx);
        let session = fixture.session_id.clone();
        let started = CaptureEvent::Started {
            session: session.clone(),
            setup: Some(Setup::Provider),
            substituted: None,
        };
        fixture
            .app_entity
            .update(cx, |app, cx| app.capture_event(&started, cx));
        cx.run_until_parked();
        assert!(cx.read(|cx| crate::application::toasts::is_showing("capture-setup", cx)));

        let failed = CaptureEvent::Ended {
            session,
            setup: Some(Setup::Provider),
            background: false,
            outcome: Err(("recording", ServiceError::Failed("recording failed".into()))),
        };
        fixture
            .app_entity
            .update(cx, |app, cx| app.capture_event(&failed, cx));
        cx.run_until_parked();
        assert!(!cx.read(|cx| crate::application::toasts::is_showing("capture-setup", cx)));

        let _ = cx.update(|cx| {
            let _ = cx.update_window(fixture.detached_window, |_, win, _| win.remove_window());
            cx.update_window(fixture.main_window, |_, win, _| win.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn a_start_cleaned_up_before_it_records_drops_its_no_transcript_notice(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::meeting::{capture::CaptureEvent, config::Setup};

        let fixture = open_app_with_detached_note(cx);
        let session = fixture.session_id.clone();
        let started = CaptureEvent::Started {
            session: session.clone(),
            setup: Some(Setup::Provider),
            substituted: None,
        };
        fixture
            .app_entity
            .update(cx, |app, cx| app.capture_event(&started, cx));
        cx.run_until_parked();
        assert!(cx.read(|cx| crate::application::toasts::is_showing("capture-setup", cx)));

        let failed = CaptureEvent::Ended {
            session,
            setup: None,
            background: false,
            outcome: Err((
                "start",
                ServiceError::Failed("Capture ended before starting.".into()),
            )),
        };
        fixture
            .app_entity
            .update(cx, |app, cx| app.capture_event(&failed, cx));
        cx.run_until_parked();
        assert!(!cx.read(|cx| crate::application::toasts::is_showing("capture-setup", cx)));

        let _ = cx.update(|cx| {
            let _ = cx.update_window(fixture.detached_window, |_, win, _| win.remove_window());
            cx.update_window(fixture.main_window, |_, win, _| win.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn a_retry_that_fails_to_start_keeps_the_last_recordings_saved_notice(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::meeting::{capture::CaptureEvent, config::Setup};

        let fixture = open_app_with_detached_note(cx);
        let session = fixture.session_id.clone();
        let saved = [
            CaptureEvent::Started {
                session: session.clone(),
                setup: Some(Setup::Provider),
                substituted: None,
            },
            CaptureEvent::Ended {
                session: session.clone(),
                setup: Some(Setup::Provider),
                background: false,
                outcome: Ok(None),
            },
        ];
        for event in &saved {
            fixture
                .app_entity
                .update(cx, |app, cx| app.capture_event(event, cx));
            cx.run_until_parked();
        }
        assert!(cx.read(|cx| crate::application::toasts::is_showing("capture-setup", cx)));

        let retry_failed = CaptureEvent::Ended {
            session,
            setup: None,
            background: false,
            outcome: Err((
                "start",
                ServiceError::Failed("Recording could not start.".into()),
            )),
        };
        fixture
            .app_entity
            .update(cx, |app, cx| app.capture_event(&retry_failed, cx));
        cx.run_until_parked();
        assert!(cx.read(|cx| crate::application::toasts::is_showing("capture-setup", cx)));

        let _ = cx.update(|cx| {
            let _ = cx.update_window(fixture.detached_window, |_, win, _| win.remove_window());
            cx.update_window(fixture.main_window, |_, win, _| win.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn recording_without_transcription_setup_keeps_its_audio_to_transcribe_once_set_up(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::meeting::{config::Setup, live::CaptureMode};
        use owhisper_interface::batch::{Alternatives, Channel, Response, Results, Word};

        let _capture_lock =
            futures::executor::block_on(crate::meeting::capture::CAPTURE_TEST_LOCK.lock());
        let fixture = open_app_with_detached_note(cx);
        let session = fixture.session_id.clone();
        futures::executor::block_on(
            fixture.runtime
                .submit(|services| async move {
                    services
                        .executor
                        .execute(
                            "INSERT OR REPLACE INTO app_settings (id, value_json) VALUES ('current_stt_provider', '\"\"')".into(),
                            vec![],
                        )
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))
                })
                .unwrap()
                .receive(),
        )
        .unwrap();
        let provider_services = crate::meeting::config::ProviderServices {
            runtime: fixture.runtime.clone(),
            local: Arc::new(|_| {
                Box::pin(async { Err(ServiceError::Unsupported("No on-device engine.".into())) })
            }),
            on_device: Arc::new(|| Box::pin(async { Default::default() })),
        };
        let storage = Arc::new(super::super::ProfileStorage {
            root: fixture._profile.path().to_path_buf(),
            vault: fixture._profile.path().to_path_buf(),
        });
        let capture = crate::meeting::capture::CaptureService::spawn(
            fixture.runtime.clone(),
            Arc::new(grail_audio_mock::MockAudio::new(1)),
            storage,
            provider_services.start_resolver(),
        )
        .unwrap();
        let mut ready_rx = capture.devices().unwrap();
        wait_until(cx, |_| ready_rx.try_recv().is_ok());
        cx.update(|cx| {
            fixture.app_entity.update(cx, |app, _| {
                app.services.as_mut().unwrap().capture = capture.clone();
            });
            cx.global_mut::<crate::meeting::MeetingServices>().capture = capture.clone();
        });

        let mut start_rx = capture.start(session.clone()).unwrap();
        wait_until(cx, |cx| {
            fixture.app_entity.update(cx, |app, cx| app.native_tick(cx));
            matches!(start_rx.try_recv(), Ok(Ok(())))
        });
        wait_until(cx, |cx| {
            fixture.app_entity.update(cx, |app, cx| app.native_tick(cx));
            cx.read(|cx| crate::application::toasts::is_showing("capture-setup", cx))
        });
        cx.read(|cx| {
            let live = crate::meeting::live::LiveState::global(cx).unwrap();
            assert_eq!(
                live.read(cx).session(&session).map(|live| live.capture),
                Some(CaptureMode::SetupRequired(Setup::Provider))
            );
            assert!(
                !fixture
                    .app_entity
                    .read(cx)
                    .toasts
                    .read(cx)
                    .has_active_action("capture-setup")
            );
        });

        let mut stop_rx = capture.stop().unwrap();
        wait_until(cx, |cx| {
            fixture.app_entity.update(cx, |app, cx| app.native_tick(cx));
            matches!(stop_rx.try_recv(), Ok(Ok(())))
        });
        wait_until(cx, |cx| {
            fixture.app_entity.update(cx, |app, cx| app.native_tick(cx));
            capture.take_update(u64::MAX).phase == crate::meeting::capture::Phase::Idle
        });
        assert!(capture.take_update(u64::MAX).error.is_none());
        let audio =
            futures::executor::block_on(capture.audio_path(session.clone()).unwrap()).unwrap();
        assert!(audio.unwrap().is_file(), "the recording keeps its audio");

        wait_until(cx, |cx| {
            cx.read(|cx| {
                fixture
                    .app_entity
                    .read(cx)
                    .toasts
                    .read(cx)
                    .has_active_action("capture-setup")
            })
        });
        let triggered = cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, cx| {
                crate::application::toasts::trigger_action("capture-setup", window, cx)
            })
            .unwrap()
        });
        assert!(triggered);
        wait_until(cx, |cx| {
            cx.read(|cx| {
                fixture
                    .app_entity
                    .read(cx)
                    .product
                    .as_ref()
                    .is_some_and(|product| product.read(cx).active_section() == "transcription")
            })
        });

        let transcriber: crate::meeting::upload::Transcriber = Arc::new(|_, _, _, _, _| {
            let words = ["Kept", "audio."]
                .iter()
                .enumerate()
                .map(|(index, text)| Word {
                    word: text.to_lowercase(),
                    start: index as f64 * 0.5,
                    end: index as f64 * 0.5 + 0.4,
                    confidence: 1.,
                    channel: 0,
                    speaker: Some(0),
                    punctuated_word: Some((*text).into()),
                })
                .collect();
            Box::pin(async move {
                Ok(crate::meeting::upload::Transcription {
                    response: Response {
                        metadata: json!({}),
                        results: Results {
                            channels: vec![Channel {
                                alternatives: vec![Alternatives {
                                    transcript: "Kept audio.".into(),
                                    confidence: 1.,
                                    words,
                                }],
                            }],
                        },
                    },
                    provider: "deepgram".into(),
                    model: "nova-3".into(),
                    coverage: None,
                })
            })
        });
        let transcribed = Arc::new(std::sync::Mutex::new(Vec::<SessionId>::new()));
        let transcribed_sink = transcribed.clone();
        let _uploads_sub = cx.update(|cx| {
            cx.set_global(crate::meeting::upload::TranscriberGlobal(transcriber));
            let uploads = crate::meeting::upload::Uploads::global(cx);
            uploads.update(cx, |uploads, cx| {
                uploads.retranscribe(&fixture.runtime, session.clone(), cx)
            });
            cx.subscribe(&uploads, move |_, event, _| {
                if let crate::meeting::upload::UploadEvent::Transcribed(session) = event {
                    transcribed_sink.lock().unwrap().push(session.clone());
                }
            })
        });
        let store = crate::meeting::store::TranscriptStore(fixture.runtime.clone());
        wait_until(cx, |_| {
            futures::executor::block_on(
                store
                    .load(session.clone(), CancellationToken::new())
                    .unwrap()
                    .receive(),
            )
            .is_ok_and(|loaded| {
                loaded.transcripts.iter().any(|transcript| {
                    transcript
                        .words
                        .iter()
                        .any(|word| word.text.trim() == "Kept")
                })
            })
        });
        wait_until(cx, |_| transcribed.lock().unwrap().contains(&session));

        let _ = cx.update(|cx| {
            let _ = cx.update_window(fixture.detached_window, |_, win, _| win.remove_window());
            cx.update_window(fixture.main_window, |_, win, _| win.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn ui_stays_rendered_while_writers_paused_and_closing_and_allows_quit_shortcuts(
        cx: &mut gpui::TestAppContext,
    ) {
        use futures::channel::oneshot;

        let fixture = open_app_with_detached_note(cx);
        let draw_has_summary =
            |window: gpui::AnyWindowHandle, cx: &mut gpui::TestAppContext| -> bool {
                let mut visual = gpui::VisualTestContext::from_window(window, cx);
                visual.update(|window, cx| window.draw(cx).clear(cx));
                visual.run_until_parked();
                visual.debug_bounds("summary-editor").is_some_and(|bounds| {
                    bounds.size.width > gpui::px(0.) && bounds.size.height > gpui::px(0.)
                })
            };

        assert!(
            draw_has_summary(fixture.main_window, cx),
            "baseline main window should render workspace summary editor"
        );
        assert!(
            draw_has_summary(fixture.detached_window, cx),
            "baseline detached note window should render summary editor"
        );

        let pause = cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.pause_writers(cx))
        });
        let (pause_tx, mut pause_rx) = oneshot::channel();
        cx.spawn(async move |_| {
            let _ = pause_tx.send(pause.await);
        })
        .detach();
        wait_until(cx, |_| {
            pause_rx
                .try_recv()
                .ok()
                .flatten()
                .transpose()
                .unwrap()
                .is_some()
        });
        cx.read(|cx| assert!(fixture.app_entity.read(cx).writers_paused));
        assert!(
            draw_has_summary(fixture.main_window, cx),
            "main window must keep workspace rendered while writers_paused"
        );
        assert!(
            draw_has_summary(fixture.detached_window, cx),
            "detached note window must stay rendered while writers_paused"
        );
        let dispatch_key = |window: gpui::AnyWindowHandle,
                            focus: gpui::FocusHandle,
                            keystroke: gpui::Keystroke,
                            cx: &mut gpui::TestAppContext|
         -> gpui::DispatchEventResult {
            cx.update(|cx| {
                cx.update_window(window, |_, window, cx| {
                    focus.focus(window, cx);
                    window.draw(cx).clear(cx);
                    window.dispatch_event(
                        gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                            keystroke,
                            is_held: false,
                            prefer_character_input: false,
                        }),
                        cx,
                    )
                })
                .unwrap()
            })
        };
        let main_focus = cx.read(|cx| fixture.main_summary.focus_handle(cx));
        let detached_focus = cx.read(|cx| fixture.detached_summary.focus_handle(cx));
        let quit_key = "ctrl-q";

        assert!(!try_edit(
            fixture.main_window,
            &fixture.main_memo,
            " blocked",
            cx
        ));
        assert!(
            !dispatch_key(
                fixture.main_window,
                main_focus.clone(),
                gpui::Keystroke::parse("a").unwrap(),
                cx,
            )
            .propagate,
            "non-quit keystroke must be blocked on main window while writers_paused"
        );
        assert!(
            dispatch_key(
                fixture.main_window,
                main_focus.clone(),
                gpui::Keystroke::parse(quit_key).unwrap(),
                cx,
            )
            .propagate,
            "quit shortcut must propagate on focused main window while writers_paused"
        );
        assert!(
            dispatch_key(
                fixture.detached_window,
                detached_focus.clone(),
                gpui::Keystroke::parse(quit_key).unwrap(),
                cx,
            )
            .propagate,
            "quit shortcut must propagate on focused detached window while writers_paused"
        );

        let (flush_started_tx, mut flush_started_rx) = oneshot::channel::<()>();
        let (release_flush, held_flush) = oneshot::channel::<()>();
        let flush_started_tx = Arc::new(std::sync::Mutex::new(Some(flush_started_tx)));
        futures::executor::block_on(
            fixture
                .runtime
                .register_flush(Box::new(move || {
                    let started = flush_started_tx.clone();
                    Box::pin(async move {
                        if let Some(tx) = started.lock().unwrap().take() {
                            let _ = tx.send(());
                        }
                        let _ = held_flush.await;
                        Ok(())
                    })
                }))
                .unwrap()
                .receive(),
        )
        .unwrap();

        cx.update(|cx| {
            fixture.app_entity.update(cx, |app, cx| {
                app.resume_writers(cx);
                app.request_quit(cx);
            });
        });
        wait_until(cx, |_| flush_started_rx.try_recv().ok().flatten().is_some());
        cx.read(|cx| assert!(fixture.app_entity.read(cx).closing));
        assert!(
            draw_has_summary(fixture.main_window, cx),
            "main window must keep workspace rendered while closing"
        );
        assert!(
            draw_has_summary(fixture.detached_window, cx),
            "detached note window must stay rendered while closing"
        );

        let letter_main = dispatch_key(
            fixture.main_window,
            main_focus.clone(),
            gpui::Keystroke::parse("a").unwrap(),
            cx,
        );
        assert!(
            !letter_main.propagate,
            "non-quit keystroke must be blocked on main window while closing"
        );
        let letter_detached = dispatch_key(
            fixture.detached_window,
            detached_focus.clone(),
            gpui::Keystroke::parse("a").unwrap(),
            cx,
        );
        assert!(
            !letter_detached.propagate,
            "non-quit keystroke must be blocked on detached note window while closing"
        );
        let quit_main = dispatch_key(
            fixture.main_window,
            main_focus.clone(),
            gpui::Keystroke::parse(quit_key).unwrap(),
            cx,
        );
        assert!(
            quit_main.propagate,
            "quit shortcut must propagate on focused main window during pre-deadline closing"
        );
        let quit_detached = dispatch_key(
            fixture.detached_window,
            detached_focus,
            gpui::Keystroke::parse(quit_key).unwrap(),
            cx,
        );
        assert!(
            quit_detached.propagate,
            "quit shortcut must propagate on focused detached note window while closing"
        );
        let alt_quit_key = "alt-f4";
        let alt_quit_main = dispatch_key(
            fixture.main_window,
            main_focus,
            gpui::Keystroke::parse(alt_quit_key).unwrap(),
            cx,
        );
        assert!(
            alt_quit_main.propagate,
            "secondary quit shortcut must propagate on focused main window while closing"
        );

        let _ = release_flush.send(());
        wait_until(cx, |cx| cx.read(|cx| fixture.app_entity.read(cx).drained));
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn timed_out_quit_drain_allows_second_quit_and_quit_anyway_action(
        cx: &mut gpui::TestAppContext,
    ) {
        use futures::channel::oneshot;

        #[derive(Clone, Copy)]
        enum EscapeHatch {
            SecondQuit,
            ToastAction,
            MainQuitShortcutKeyDown,
            DetachedQuitShortcutKeyDown,
        }

        let native_events = crate::native_events::NativeEvents::default();
        cx.update(|cx| native_events.install_menu_actions(cx));

        let quit_key = "ctrl-q";

        for hatch in [
            EscapeHatch::SecondQuit,
            EscapeHatch::ToastAction,
            EscapeHatch::MainQuitShortcutKeyDown,
            EscapeHatch::DetachedQuitShortcutKeyDown,
        ] {
            let fixture = open_app_with_detached_note(cx);
            let (flush_started_tx, mut flush_started_rx) = oneshot::channel::<()>();
            let (release_flush, held_flush) = oneshot::channel::<()>();
            let flush_started_tx = Arc::new(std::sync::Mutex::new(Some(flush_started_tx)));
            futures::executor::block_on(
                fixture
                    .runtime
                    .register_flush(Box::new(move || {
                        let started = flush_started_tx.clone();
                        Box::pin(async move {
                            if let Some(tx) = started.lock().unwrap().take() {
                                let _ = tx.send(());
                            }
                            let _ = held_flush.await;
                            Ok(())
                        })
                    }))
                    .unwrap()
                    .receive(),
            )
            .unwrap();

            cx.update(|cx| {
                fixture
                    .app_entity
                    .update(cx, |app, cx| app.request_quit(cx));
            });
            wait_until(cx, |_| flush_started_rx.try_recv().ok().flatten().is_some());

            cx.update(|cx| {
                fixture
                    .app_entity
                    .update(cx, |app, cx| app.request_quit(cx));
            });
            cx.run_until_parked();
            cx.read(|cx| {
                let app = fixture.app_entity.read(cx);
                assert!(app.closing && !app.drain_timed_out && !app.drained);
            });

            cx.executor().advance_clock(Duration::from_secs(13));
            wait_until(cx, |cx| {
                cx.read(|cx| {
                    let app = fixture.app_entity.read(cx);
                    app.closing && app.drain_timed_out && !app.drained
                })
            });
            cx.read(|cx| {
                assert!(
                    fixture
                        .app_entity
                        .read(cx)
                        .toasts
                        .read(cx)
                        .has_active_action("quit"),
                    "timed-out quit drain must expose an actionable quit toast"
                );
            });

            match hatch {
                EscapeHatch::ToastAction => {
                    let triggered = cx.update(|cx| {
                        cx.update_window(fixture.main_window, |_, window, cx| {
                            crate::application::toasts::trigger_action("quit", window, cx)
                        })
                        .unwrap()
                    });
                    assert!(triggered, "quit toast escape-hatch action should trigger");
                }
                EscapeHatch::SecondQuit => {
                    cx.update(|cx| {
                        fixture
                            .app_entity
                            .update(cx, |app, cx| app.request_quit(cx));
                    });
                }
                EscapeHatch::MainQuitShortcutKeyDown | EscapeHatch::DetachedQuitShortcutKeyDown => {
                    let (target_window, child_focus) = match hatch {
                        EscapeHatch::MainQuitShortcutKeyDown => (
                            fixture.main_window,
                            cx.read(|cx| fixture.main_summary.focus_handle(cx)),
                        ),
                        EscapeHatch::DetachedQuitShortcutKeyDown => (
                            fixture.detached_window,
                            cx.read(|cx| fixture.detached_summary.focus_handle(cx)),
                        ),
                        _ => unreachable!(),
                    };
                    let dispatch_quit = |window: gpui::AnyWindowHandle,
                                         focus: Option<gpui::FocusHandle>,
                                         is_held: bool,
                                         cx: &mut gpui::TestAppContext|
                     -> gpui::DispatchEventResult {
                        cx.update(|cx| {
                            cx.update_window(window, |_, window, cx| {
                                match focus {
                                    Some(focus) => {
                                        focus.focus(window, cx);
                                        window.draw(cx).clear(cx);
                                    }
                                    None => window.blur(cx),
                                }
                                window.dispatch_event(
                                    gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                                        keystroke: gpui::Keystroke::parse(quit_key).unwrap(),
                                        is_held,
                                        prefer_character_input: false,
                                    }),
                                    cx,
                                )
                            })
                            .unwrap()
                        })
                    };
                    for focus in [Some(child_focus), None] {
                        let held = dispatch_quit(target_window, focus, true, cx);
                        assert!(
                            !held.propagate,
                            "held quit shortcut repeat after drain deadline must be swallowed"
                        );
                        assert!(
                            native_events.next().is_none(),
                            "held quit shortcut repeat must not fire the Quit keybinding during timed-out drain"
                        );
                        cx.run_until_parked();
                        cx.read(|cx| {
                            let app = fixture.app_entity.read(cx);
                            assert!(
                                app.closing && app.drain_timed_out && !app.drained,
                                "held quit shortcut repeat must not force-quit after drain deadline"
                            );
                        });
                    }
                    let fresh = dispatch_quit(target_window, None, false, cx);
                    assert!(
                        !fresh.propagate,
                        "fresh quit shortcut force-quit after drain deadline must stop propagation"
                    );
                    assert!(
                        native_events.next().is_none(),
                        "fresh quit shortcut must hand off to the repeat-aware handler during timed-out drain"
                    );
                }
            }

            wait_until(cx, |cx| {
                cx.read(|cx| {
                    let app = fixture.app_entity.read(cx);
                    app.drained && !app.closing && !app.drain_timed_out
                })
            });

            let _ = release_flush.send(());
            let _ = futures::executor::block_on(fixture.runtime.shutdown());
        }
    }

    #[gpui::test]
    fn title_bar_drag_clicks_keep_chrome_shortcuts_active_and_unblocking_restores_focus(
        cx: &mut gpui::TestAppContext,
    ) {
        use futures::channel::oneshot;

        let fixture = open_app_with_detached_note(cx);
        cx.simulate_window_decorations_change(
            fixture.main_window,
            gpui::Decorations::Client {
                tiling: gpui::Tiling::default(),
            },
        );

        let main_summary_focus = cx.read(|cx| fixture.main_summary.focus_handle(cx));
        let detached_summary_focus = cx.read(|cx| fixture.detached_summary.focus_handle(cx));
        let workspace_focus = cx.read(|cx| fixture.app_entity.read(cx).workspace.focus_handle(cx));

        let draw_window = |window: gpui::AnyWindowHandle, cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
                    .unwrap();
            });
            cx.run_until_parked();
        };
        let has_file_menu =
            |window: gpui::AnyWindowHandle, cx: &mut gpui::TestAppContext| -> bool {
                let mut visual = gpui::VisualTestContext::from_window(window, cx);
                visual.update(|window, cx| window.draw(cx).clear(cx));
                visual.run_until_parked();
                visual
                    .debug_bounds("application-menu-file")
                    .is_some_and(|bounds| {
                        bounds.size.width > gpui::px(0.) && bounds.size.height > gpui::px(0.)
                    })
            };
        let click_point = |window: gpui::AnyWindowHandle,
                           position: gpui::Point<gpui::Pixels>,
                           cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                cx.update_window(window, |_, window, cx| {
                    window.dispatch_event(
                        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                            button: gpui::MouseButton::Left,
                            position,
                            modifiers: gpui::Modifiers::none(),
                            click_count: 1,
                            first_mouse: false,
                        }),
                        cx,
                    );
                    window.dispatch_event(
                        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                            button: gpui::MouseButton::Left,
                            position,
                            modifiers: gpui::Modifiers::none(),
                            click_count: 1,
                        }),
                        cx,
                    );
                    window.draw(cx).clear(cx);
                })
                .unwrap();
            });
            cx.run_until_parked();
        };
        let dispatch_key = |window: gpui::AnyWindowHandle,
                            key: &'static str,
                            is_held: bool,
                            cx: &mut gpui::TestAppContext|
         -> gpui::DispatchEventResult {
            let keystroke = gpui::Keystroke::parse(key).unwrap();
            cx.update(|cx| {
                cx.update_window(window, |_, window, cx| {
                    window.dispatch_event(
                        gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                            keystroke,
                            is_held,
                            prefer_character_input: false,
                        }),
                        cx,
                    )
                })
                .unwrap()
            })
        };
        let pause_and_wait = |cx: &mut gpui::TestAppContext| {
            let pause = cx.update(|cx| {
                fixture
                    .app_entity
                    .update(cx, |app, cx| app.pause_writers(cx))
            });
            let (tx, mut rx) = oneshot::channel();
            cx.spawn(async move |_| {
                let _ = tx.send(pause.await);
            })
            .detach();
            wait_until(cx, |_| {
                rx.try_recv().ok().flatten().transpose().unwrap().is_some()
            });
        };

        cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, cx| {
                main_summary_focus.focus(window, cx);
            })
            .unwrap();
            cx.update_window(fixture.detached_window, |_, window, cx| {
                detached_summary_focus.focus(window, cx);
            })
            .unwrap();
        });
        let drag_center = {
            let mut visual = gpui::VisualTestContext::from_window(fixture.main_window, cx);
            visual.update(|window, cx| window.draw(cx).clear(cx));
            visual.run_until_parked();
            visual
                .debug_bounds("window-drag")
                .expect("title bar drag area should render when window chrome is active")
                .center()
        };
        draw_window(fixture.detached_window, cx);
        cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, _| {
                assert!(main_summary_focus.is_focused(window));
            })
            .unwrap();
        });

        click_point(fixture.main_window, drag_center, cx);
        cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, _| {
                assert!(
                    main_summary_focus.is_focused(window),
                    "clicking the title-bar drag area while active must preserve editor focus"
                );
            })
            .unwrap();
        });
        let is_fullscreen =
            |window: gpui::AnyWindowHandle, cx: &mut gpui::TestAppContext| -> bool {
                cx.update(|cx| {
                    cx.update_window(window, |_, window, _| window.is_fullscreen())
                        .unwrap()
                })
            };
        assert!(!is_fullscreen(fixture.main_window, cx));
        assert!(
            !dispatch_key(fixture.main_window, "f11", false, cx).propagate,
            "F11 must reach chrome_key after clicking the title-bar drag area"
        );
        assert!(
            is_fullscreen(fixture.main_window, cx),
            "F11 must toggle fullscreen after clicking the title-bar drag area"
        );
        assert!(
            !dispatch_key(fixture.main_window, "alt-f", false, cx).propagate,
            "Alt+F must reach chrome_key after clicking the title-bar drag area"
        );
        assert!(
            has_file_menu(fixture.main_window, cx),
            "Alt+F must visibly open the File menu"
        );
        assert!(!dispatch_key(fixture.main_window, "escape", false, cx).propagate);
        assert!(
            !has_file_menu(fixture.main_window, cx),
            "Escape must dismiss the File menu"
        );
        cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, _| {
                assert!(
                    main_summary_focus.is_focused(window),
                    "closing the File menu must keep editor focus"
                );
            })
            .unwrap();
        });

        pause_and_wait(cx);
        draw_window(fixture.main_window, cx);
        draw_window(fixture.detached_window, cx);
        click_point(fixture.main_window, drag_center, cx);
        cx.update(|cx| {
            cx.update_window(fixture.detached_window, |_, window, cx| {
                window.blur(cx);
                window.draw(cx).clear(cx);
            })
            .unwrap();
        });
        assert!(!dispatch_key(fixture.main_window, "f11", false, cx).propagate);
        assert!(
            is_fullscreen(fixture.main_window, cx),
            "F11 must stay blocked while writers are paused"
        );
        assert!(!dispatch_key(fixture.main_window, "alt-f", false, cx).propagate);
        assert!(
            !has_file_menu(fixture.main_window, cx),
            "File menu must stay closed while writers are paused"
        );

        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.resume_writers(cx));
        });
        assert!(
            !dispatch_key(fixture.main_window, "alt-f", false, cx).propagate,
            "Alt+F must work immediately after resuming writers"
        );
        assert!(
            has_file_menu(fixture.main_window, cx),
            "File menu must visibly open immediately after resuming writers"
        );
        assert!(!dispatch_key(fixture.main_window, "escape", false, cx).propagate);
        assert!(!has_file_menu(fixture.main_window, cx));
        draw_window(fixture.detached_window, cx);
        cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, _| {
                assert!(main_summary_focus.is_focused(window));
            })
            .unwrap();
            cx.update_window(fixture.detached_window, |_, window, _| {
                assert!(
                    detached_summary_focus.is_focused(window),
                    "detached note window must restore prior content focus after unblocking"
                );
            })
            .unwrap();
        });

        let pause = cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, cx| {
                window.blur(cx);
            })
            .unwrap();
            fixture
                .app_entity
                .update(cx, |app, cx| app.pause_writers(cx))
        });
        let (pause_tx, mut pause_rx) = oneshot::channel();
        cx.spawn(async move |_| {
            let _ = pause_tx.send(pause.await);
        })
        .detach();
        wait_until(cx, |_| {
            pause_rx
                .try_recv()
                .ok()
                .flatten()
                .transpose()
                .unwrap()
                .is_some()
        });
        draw_window(fixture.main_window, cx);
        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.resume_writers(cx));
        });
        draw_window(fixture.main_window, cx);
        cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, _| {
                assert!(workspace_focus.is_focused(window));
            })
            .unwrap();
        });
        click_point(fixture.main_window, drag_center, cx);
        assert!(
            !dispatch_key(fixture.main_window, "f11", false, cx).propagate,
            "F11 must still work after unblocking and clicking the drag area"
        );
        assert!(
            !is_fullscreen(fixture.main_window, cx),
            "F11 must toggle fullscreen back off after unblocking and clicking the drag area"
        );

        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn tray_quit_and_native_quit_begin_drain_immediately_without_confirmation(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::native_events::NativeEvent;

        crate::platform::os::go_headless();
        cx.executor().allow_parking();
        cx.update(crate::ui::theme::UiFonts::init);

        for event in [NativeEvent::Action(TrayAction::Quit), NativeEvent::Quit] {
            let _quit_guard = QUIT_TEST_LOCK
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let profile = tempfile::tempdir().unwrap();
            let (runtime, ready) = crate::runtime_bridge::start(desktop_runtime::Profile {
                database: profile.path().join("library.sqlite"),
            })
            .unwrap();
            let mut state = runtime.state();
            while matches!(
                *state.borrow_and_update(),
                desktop_runtime::RuntimeState::Starting
            ) {
                futures::executor::block_on(state.changed()).unwrap();
            }
            let rt = runtime.clone();
            let root_path = profile.path().to_path_buf();
            let window = cx.add_window(|window, cx| {
                ApplicationView::new(
                    rt,
                    ready,
                    crate::launch::Storage {
                        channel: None,
                        root: root_path.clone(),
                        database_dir: root_path.clone(),
                        pointer: Some(root_path.join("storage.json")),
                    },
                    window,
                    cx,
                )
            });
            let main_window: gpui::AnyWindowHandle = window.into();
            let app = window.update(cx, |_, _, cx| cx.entity()).unwrap();

            let _ = cx.update(|cx| {
                cx.update_window(main_window, |_, window, cx| {
                    app.update(cx, |app, cx| app.native_event(event, window, cx));
                })
            });
            assert!(
                cx.read(|cx| {
                    let app = app.read(cx);
                    app.closing || app.drained
                }),
                "quit must start draining immediately without a confirmation dialog"
            );
            assert!(
                !cx.read(|cx| crate::application::toasts::is_showing("quit", cx)),
                "a routine quit must not show a progress toast"
            );
            wait_until(cx, |cx| cx.read(|cx| app.read(cx).drained));
            let _ = cx
                .update(|cx| cx.update_window(main_window, |_, window, _| window.remove_window()));
            let _ = futures::executor::block_on(runtime.shutdown());
        }
    }

    #[gpui::test]
    fn an_accepted_quit_hides_windows_at_once_and_a_stopped_one_shows_them_again(
        cx: &mut gpui::TestAppContext,
    ) {
        let fixture = open_app_with_detached_note(cx);
        let note = cx.read(|cx| {
            fixture
                .app_entity
                .read(cx)
                .workspace
                .read(cx)
                .note()
                .clone()
        });
        cx.update(|cx| {
            note.update(cx, |note, cx| {
                note.edit_title_draft("Unsaved title".into(), cx)
            });
        });
        change_title_elsewhere(&fixture, "Renamed elsewhere");

        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit(cx));
        });
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            assert!(!app.meeting_live());
            assert!(app.closing);
            assert!(
                app.lifecycle.quit_hidden,
                "an accepted quit hides its windows before the drain finishes"
            );
        });
        wait_until(cx, |cx| cx.read(|cx| !fixture.app_entity.read(cx).closing));
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            assert!(!app.drained, "an unsaved title must stop the quit");
            assert!(
                !app.lifecycle.quit_hidden,
                "a stopped quit must show its windows again"
            );
        });
        let _ = cx.update(|cx| {
            let _ = cx.update_window(fixture.detached_window, |_, win, _| win.remove_window());
            cx.update_window(fixture.main_window, |_, window, _| window.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn a_stopped_quit_leaves_a_full_screen_window_full_screen(cx: &mut gpui::TestAppContext) {
        let fixture = open_app_with_detached_note(cx);
        let _ = cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, _| {
                window.toggle_fullscreen()
            })
        });
        cx.run_until_parked();
        let note = cx.read(|cx| {
            fixture
                .app_entity
                .read(cx)
                .workspace
                .read(cx)
                .note()
                .clone()
        });
        cx.update(|cx| {
            note.update(cx, |note, cx| {
                note.edit_title_draft("Unsaved title".into(), cx)
            });
        });
        change_title_elsewhere(&fixture, "Renamed elsewhere");

        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit(cx));
        });
        wait_until(cx, |cx| cx.read(|cx| !fixture.app_entity.read(cx).closing));
        assert!(!cx.read(|cx| fixture.app_entity.read(cx).drained));
        let full_screen = cx
            .update(|cx| {
                cx.update_window(fixture.main_window, |_, window, _| window.is_fullscreen())
            })
            .unwrap();
        assert!(
            full_screen,
            "a stopped quit must not take the main window out of full screen"
        );
        let _ = cx.update(|cx| {
            let _ = cx.update_window(fixture.detached_window, |_, win, _| win.remove_window());
            cx.update_window(fixture.main_window, |_, window, _| window.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn quit_saves_a_title_still_being_typed_in_any_note_window(cx: &mut gpui::TestAppContext) {
        for (detached, enter_pressed) in [(false, false), (true, false), (false, true)] {
            let fixture = open_app_with_detached_note(cx);
            let note = if detached {
                detached_note(&fixture, cx)
            } else {
                cx.read(|cx| {
                    fixture
                        .app_entity
                        .read(cx)
                        .workspace
                        .read(cx)
                        .note()
                        .clone()
                })
            };
            cx.update(|cx| {
                note.update(cx, |note, cx| {
                    note.edit_title_draft("Typed before quitting".into(), cx);
                    if enter_pressed {
                        note.rename(cx);
                    }
                });
                fixture
                    .app_entity
                    .update(cx, |app, cx| app.request_quit(cx));
            });
            wait_until(cx, |cx| {
                cx.read(|cx| {
                    let app = fixture.app_entity.read(cx);
                    app.drained || !app.closing
                })
            });
            assert!(
                cx.read(|cx| fixture.app_entity.read(cx).drained),
                "quit must save the title instead of pausing (detached: {detached}, enter: {enter_pressed})"
            );
            let _ = cx.update(|cx| {
                let _ = cx.update_window(fixture.detached_window, |_, win, _| win.remove_window());
                cx.update_window(fixture.main_window, |_, window, _| window.remove_window())
            });
            let _ = futures::executor::block_on(fixture.runtime.shutdown());
            let (reopened, _ready) = crate::runtime_bridge::start(desktop_runtime::Profile {
                database: fixture._profile.path().join("library.sqlite"),
            })
            .unwrap();
            let mut state = reopened.state();
            while matches!(
                *state.borrow_and_update(),
                desktop_runtime::RuntimeState::Starting
            ) {
                futures::executor::block_on(state.changed()).unwrap();
            }
            assert_eq!(
                stored_title(&reopened, &fixture.session_id),
                "Typed before quitting"
            );
            let _ = futures::executor::block_on(reopened.shutdown());
        }
    }

    #[gpui::test]
    fn a_title_that_cannot_save_at_quit_pauses_the_quit_and_keeps_every_draft(
        cx: &mut gpui::TestAppContext,
    ) {
        let fixture = open_app_with_detached_note(cx);
        let main_note = cx.read(|cx| {
            fixture
                .app_entity
                .read(cx)
                .workspace
                .read(cx)
                .note()
                .clone()
        });
        let detached = detached_note(&fixture, cx);
        cx.update(|cx| {
            main_note.update(cx, |note, cx| {
                note.edit_title_draft("Main draft".into(), cx)
            });
            detached.update(cx, |note, cx| {
                note.edit_title_draft("Detached draft".into(), cx)
            });
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit(cx));
        });
        wait_until(cx, |cx| cx.read(|cx| !fixture.app_entity.read(cx).closing));
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            assert!(
                !app.drained,
                "a title that fails to save must stop the quit"
            );
            assert!(
                !app.lifecycle.quit_hidden,
                "a stopped quit must show its windows again"
            );
            assert!(
                detached.read(cx).has_unsaved_title(cx),
                "the draft that lost the save race must be kept"
            );
        });
        assert_eq!(
            stored_title(&fixture.runtime, &fixture.session_id),
            "Main draft"
        );
        let _ = cx.update(|cx| {
            let _ = cx.update_window(fixture.detached_window, |_, win, _| win.remove_window());
            cx.update_window(fixture.main_window, |_, window, _| window.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn quit_right_after_typing_drains_instead_of_refusing_on_a_stale_dirty_flag(
        cx: &mut gpui::TestAppContext,
    ) {
        let fixture = open_app_with_detached_note(cx);
        assert!(try_edit(
            fixture.main_window,
            &fixture.main_memo,
            " typed right before quitting",
            cx
        ));
        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit(cx));
        });
        wait_until(cx, |cx| {
            cx.read(|cx| {
                let app = fixture.app_entity.read(cx);
                app.drained || !app.closing
            })
        });
        assert!(
            cx.read(|cx| fixture.app_entity.read(cx).drained),
            "quit must drain once the typed edit is saved instead of refusing on a stale dirty flag"
        );
        let _ = cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, _| window.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    const LEFT_NOTE_UNSAVED: &str = "A note you left was not saved; reopen it to retry.";

    fn run_sql(runtime: &desktop_runtime::RuntimeHandle, sql: String) -> Vec<serde_json::Value> {
        futures::executor::block_on(
            runtime
                .submit(move |services| async move {
                    services
                        .executor
                        .execute(sql, Vec::new())
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))
                })
                .unwrap()
                .receive(),
        )
        .unwrap()
    }

    fn stored_memo(runtime: &desktop_runtime::RuntimeHandle, id: &SessionId) -> String {
        run_sql(
            runtime,
            format!(
                "SELECT body FROM session_documents WHERE session_id = '{}' AND kind = 'note'",
                id.0
            ),
        )
        .first()
        .and_then(|row| row["body"].as_str())
        .unwrap_or_default()
        .to_owned()
    }

    fn refuse_memo_saves(runtime: &desktop_runtime::RuntimeHandle, refuse: bool) {
        for event in ["INSERT", "UPDATE"] {
            run_sql(
                runtime,
                if refuse {
                    format!(
                        "CREATE TRIGGER refuse_memo_{event} BEFORE {event} ON session_documents
                         WHEN NEW.kind = 'note' BEGIN SELECT RAISE(ABORT, 'disk is full'); END"
                    )
                } else {
                    format!("DROP TRIGGER IF EXISTS refuse_memo_{event}")
                },
            );
        }
    }

    fn hold_queue(runtime: &desktop_runtime::RuntimeHandle) -> impl FnOnce() {
        let (release, held) = futures::channel::oneshot::channel::<()>();
        let hold = runtime
            .submit(move |_| async move {
                let _ = held.await;
                Ok(())
            })
            .unwrap();
        move || {
            release.send(()).unwrap();
            futures::executor::block_on(hold.receive()).unwrap();
        }
    }

    fn new_note(fixture: &DetachedNoteFixture, title: &str) -> SessionId {
        futures::executor::block_on(fixture.runtime.create_note(title.into()).unwrap().receive())
            .unwrap()
            .summary
            .id
    }

    fn move_to(
        fixture: &DetachedNoteFixture,
        route: crate::workspace::navigation::Route,
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            fixture.app_entity.update(cx, |app, cx| {
                app.workspace
                    .update(cx, |workspace, cx| workspace.open_route(route, false, cx))
            })
        });
    }

    fn shown(
        fixture: &DetachedNoteFixture,
        cx: &mut gpui::TestAppContext,
    ) -> (crate::workspace::navigation::Route, Option<SessionId>) {
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            (
                app.workspace.read(cx).current_route(),
                app.editor
                    .as_ref()
                    .map(|editor| editor.read(cx).init.session_id.clone()),
            )
        })
    }

    fn left(fixture: &DetachedNoteFixture, id: &SessionId, cx: &mut gpui::TestAppContext) -> bool {
        cx.read(|cx| {
            fixture
                .app_entity
                .read(cx)
                .workspace
                .read(cx)
                .saving
                .contains_key(id)
        })
    }

    fn close(fixture: DetachedNoteFixture, cx: &mut gpui::TestAppContext) -> tempfile::TempDir {
        let _ = cx.update(|cx| {
            let _ = cx.update_window(fixture.detached_window, |_, window, _| {
                window.remove_window()
            });
            cx.update_window(fixture.main_window, |_, window, _| window.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
        fixture._profile
    }

    #[gpui::test]
    fn leaving_right_after_typing_moves_before_the_memo_saves(cx: &mut gpui::TestAppContext) {
        use crate::workspace::navigation::Route;

        let fixture = open_app_with_detached_note(cx);
        let release = hold_queue(&fixture.runtime);
        assert!(try_edit(
            fixture.main_window,
            &fixture.main_memo,
            " typed before leaving",
            cx
        ));
        move_to(&fixture, Route::Home, cx);
        cx.run_until_parked();
        let (route, _) = shown(&fixture, cx);
        let unsaved = cx.read(|cx| fixture.main_memo.read(cx).is_dirty());
        release();
        wait_until(cx, |cx| {
            !cx.read(|cx| fixture.main_memo.read(cx).is_dirty())
        });
        wait_until(cx, |cx| {
            cx.read(|cx| {
                fixture
                    .detached_memo
                    .read(cx)
                    .init
                    .document
                    .body
                    .contains("typed before leaving")
            })
        });
        let stored = stored_memo(&fixture.runtime, &fixture.session_id);
        close(fixture, cx);
        assert_eq!(route, Route::Home, "the move is not held by the memo save");
        assert!(unsaved, "the memo was still saving when Home showed");
        assert!(stored.contains("typed before leaving"));
    }

    #[gpui::test]
    fn opening_another_note_right_after_typing_shows_it_while_the_memo_saves(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::workspace::navigation::Route;

        let fixture = open_app_with_detached_note(cx);
        let other = new_note(&fixture, "Other note");
        assert!(try_edit(
            fixture.main_window,
            &fixture.main_memo,
            " typed before switching",
            cx
        ));
        move_to(&fixture, Route::Session(other.clone()), cx);
        let release = hold_queue(&fixture.runtime);
        wait_until(cx, |cx| {
            shown(&fixture, cx) == (Route::Session(other.clone()), Some(other.clone()))
        });
        let unsaved = cx.read(|cx| fixture.main_memo.read(cx).is_dirty())
            && left(&fixture, &fixture.session_id, cx);
        release();
        wait_until(cx, |cx| !left(&fixture, &fixture.session_id, cx));
        wait_until(cx, |cx| {
            cx.read(|cx| {
                fixture
                    .detached_memo
                    .read(cx)
                    .init
                    .document
                    .body
                    .contains("typed before switching")
            })
        });
        let stored = stored_memo(&fixture.runtime, &fixture.session_id);
        let clean = !cx.read(|cx| fixture.main_memo.read(cx).is_dirty());
        close(fixture, cx);
        assert!(
            unsaved,
            "the other note showed while the left memo was still saving"
        );
        assert!(clean && stored.contains("typed before switching"));
    }

    #[gpui::test]
    fn a_left_memo_whose_save_fails_keeps_its_draft_and_reopens_with_it(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::workspace::navigation::Route;

        let fixture = open_app_with_detached_note(cx);
        let other = new_note(&fixture, "Other note");
        refuse_memo_saves(&fixture.runtime, true);
        assert!(try_edit(
            fixture.main_window,
            &fixture.main_memo,
            " kept after a failed save",
            cx
        ));
        move_to(&fixture, Route::Session(other.clone()), cx);
        wait_until(cx, |cx| {
            cx.read(|cx| crate::application::toasts::is_showing(LEFT_NOTE_UNSAVED, cx))
        });
        let moved = shown(&fixture, cx) == (Route::Session(other.clone()), Some(other));
        let kept = left(&fixture, &fixture.session_id, cx)
            && cx.read(|cx| fixture.main_memo.read(cx).is_dirty());
        move_to(&fixture, Route::Session(fixture.session_id.clone()), cx);
        wait_until(cx, |cx| {
            shown(&fixture, cx).0 == Route::Session(fixture.session_id.clone())
        });
        let (reused, body) = cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            (
                app.editor.as_ref() == Some(&fixture.main_memo),
                fixture
                    .main_memo
                    .read(cx)
                    .document_body()
                    .unwrap_or_default(),
            )
        });
        let stale = stored_memo(&fixture.runtime, &fixture.session_id);
        refuse_memo_saves(&fixture.runtime, false);
        cx.update(|cx| fixture.main_memo.update(cx, |memo, cx| memo.retry_save(cx)));
        wait_until(cx, |cx| {
            !cx.read(|cx| fixture.main_memo.read(cx).is_dirty())
        });
        let stored = stored_memo(&fixture.runtime, &fixture.session_id);
        close(fixture, cx);
        assert!(moved, "a failed background save does not undo the move");
        assert!(kept, "the failed save keeps the left draft");
        assert!(reused, "reopening mounts the editor holding the draft");
        assert!(body.contains("kept after a failed save"));
        assert!(!stale.contains("kept after a failed save"));
        assert!(stored.contains("kept after a failed save"));
    }

    #[gpui::test]
    fn a_stale_save_completion_does_not_drop_a_newer_memo_edit(cx: &mut gpui::TestAppContext) {
        use crate::{contracts::EditorEvent, workspace::navigation::Route};

        let fixture = open_app_with_detached_note(cx);
        let other = new_note(&fixture, "Other note");
        refuse_memo_saves(&fixture.runtime, true);
        assert!(try_edit(
            fixture.main_window,
            &fixture.main_memo,
            " first",
            cx
        ));
        let stale = cx.read(|cx| fixture.main_memo.read(cx).init.document.clone());
        let complete_stale = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                fixture
                    .main_memo
                    .update(cx, |_, cx| cx.emit(EditorEvent::Saved(stale.clone())))
            })
        };
        move_to(&fixture, Route::Session(other.clone()), cx);
        wait_until(cx, |cx| {
            cx.read(|cx| crate::application::toasts::is_showing(LEFT_NOTE_UNSAVED, cx))
        });
        complete_stale(cx);
        cx.run_until_parked();
        let kept_while_left = left(&fixture, &fixture.session_id, cx);
        move_to(&fixture, Route::Session(fixture.session_id.clone()), cx);
        wait_until(cx, |cx| {
            shown(&fixture, cx)
                == (
                    Route::Session(fixture.session_id.clone()),
                    Some(fixture.session_id.clone()),
                )
        });
        assert!(try_edit(
            fixture.main_window,
            &fixture.main_memo,
            " newer",
            cx
        ));
        complete_stale(cx);
        cx.run_until_parked();
        let (dirty, body) = cx.read(|cx| {
            let memo = fixture.main_memo.read(cx);
            (memo.is_dirty(), memo.document_body().unwrap_or_default())
        });
        let blocked = cx.update(|cx| {
            fixture.app_entity.update(cx, |app, cx| {
                app.workspace
                    .update(cx, |workspace, cx| !workspace.can_flush_to_close(None, cx))
            })
        });
        refuse_memo_saves(&fixture.runtime, false);
        cx.update(|cx| fixture.main_memo.update(cx, |memo, cx| memo.retry_save(cx)));
        wait_until(cx, |cx| {
            !cx.read(|cx| fixture.main_memo.read(cx).is_dirty())
        });
        let stored = stored_memo(&fixture.runtime, &fixture.session_id);
        close(fixture, cx);
        assert!(kept_while_left, "a stale completion keeps the left draft");
        assert!(dirty && body.contains("first") && body.contains("newer"));
        assert!(blocked, "a stale completion keeps the note marked unsaved");
        assert!(stored.contains("first") && stored.contains("newer"));
    }

    #[gpui::test]
    fn deleting_a_left_note_whose_memo_is_unsaved_is_refused(cx: &mut gpui::TestAppContext) {
        use crate::workspace::{OpenNote, navigation::Route};

        let fixture = open_app_with_detached_note(cx);
        let other = new_note(&fixture, "Other note");
        refuse_memo_saves(&fixture.runtime, true);
        assert!(try_edit(
            fixture.main_window,
            &fixture.main_memo,
            " kept when deleting",
            cx
        ));
        move_to(&fixture, Route::Session(other), cx);
        wait_until(cx, |cx| {
            cx.read(|cx| crate::application::toasts::is_showing(LEFT_NOTE_UNSAVED, cx))
        });
        let ids: std::sync::Arc<[SessionId]> = [fixture.session_id.clone()].into();
        cx.update(|cx| {
            fixture.app_entity.update(cx, |app, cx| {
                app.workspace.update(cx, |workspace, cx| {
                    workspace.handle_note(&OpenNote::Delete(ids), cx)
                })
            })
        });
        wait_until(cx, |cx| {
            cx.read(|cx| {
                crate::application::toasts::is_showing(
                    "Could not save this note's latest edits, so it was not deleted.",
                    cx,
                )
            })
        });
        let kept = left(&fixture, &fixture.session_id, cx)
            && cx.read(|cx| {
                fixture
                    .main_memo
                    .read(cx)
                    .document_body()
                    .is_some_and(|body| body.contains("kept when deleting"))
            });
        close(fixture, cx);
        assert!(kept, "the refused delete keeps the left draft");
    }

    #[gpui::test]
    fn a_late_save_of_a_left_memo_does_not_cancel_a_newer_move(cx: &mut gpui::TestAppContext) {
        use crate::{contracts::EditorEvent, workspace::navigation::Route};

        let fixture = open_app_with_detached_note(cx);
        let second = new_note(&fixture, "Second note");
        let third = new_note(&fixture, "Third note");
        refuse_memo_saves(&fixture.runtime, true);
        assert!(try_edit(
            fixture.main_window,
            &fixture.main_memo,
            " left behind",
            cx
        ));
        move_to(&fixture, Route::Session(second), cx);
        wait_until(cx, |cx| {
            cx.read(|cx| crate::application::toasts::is_showing(LEFT_NOTE_UNSAVED, cx))
        });
        move_to(&fixture, Route::Session(third.clone()), cx);
        let stale = cx.read(|cx| fixture.main_memo.read(cx).init.document.clone());
        cx.update(|cx| {
            fixture
                .main_memo
                .update(cx, |_, cx| cx.emit(EditorEvent::Saved(stale)))
        });
        wait_until(cx, |cx| shown(&fixture, cx).1 == Some(third.clone()));
        let route = shown(&fixture, cx).0;
        let kept = left(&fixture, &fixture.session_id, cx);
        close(fixture, cx);
        assert_eq!(
            route,
            Route::Session(third),
            "the newer move is not cancelled"
        );
        assert!(kept);
    }

    fn fail_while_offscreen(
        destination: crate::workspace::navigation::Route,
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::{contracts::EditorEvent, workspace::navigation::Route};

        const UNSAVED: &str = "Save or restore unsaved edits before closing or changing tabs.";
        let fixture = open_app_with_detached_note(cx);
        let other = new_note(&fixture, "Other note");
        let failures = std::rc::Rc::new(std::cell::Cell::new(0));
        let _failures = cx.update(|cx| {
            let failures = failures.clone();
            cx.subscribe(&fixture.main_memo, move |_, event: &EditorEvent, _| {
                if matches!(event, EditorEvent::SaveFailed { .. }) {
                    failures.set(failures.get() + 1);
                }
            })
        });
        refuse_memo_saves(&fixture.runtime, true);
        assert!(try_edit(
            fixture.main_window,
            &fixture.main_memo,
            " typed before an offscreen failure",
            cx
        ));
        move_to(&fixture, destination.clone(), cx);
        let moved = shown(&fixture, cx).0 == destination;
        wait_until(cx, |_| failures.get() == 1);
        cx.run_until_parked();
        let (notified, refused, still_mounted) = cx.read(|cx| {
            (
                crate::application::toasts::is_showing(LEFT_NOTE_UNSAVED, cx),
                crate::application::toasts::is_showing(UNSAVED, cx),
                fixture.app_entity.read(cx).editor.as_ref() == Some(&fixture.main_memo),
            )
        });
        move_to(&fixture, Route::Session(other.clone()), cx);
        let stale = cx.read(|cx| fixture.main_memo.read(cx).init.session_id.clone());
        cx.update(|cx| {
            fixture.main_memo.update(cx, |_, cx| {
                cx.emit(EditorEvent::SaveFailed {
                    session_id: stale,
                    error: ServiceError::Failed("disk is full".into()),
                })
            })
        });
        wait_until(cx, |cx| shown(&fixture, cx).1 == Some(other.clone()));
        let newer_move = shown(&fixture, cx).0 == Route::Session(other);
        move_to(&fixture, Route::Session(fixture.session_id.clone()), cx);
        wait_until(cx, |cx| {
            shown(&fixture, cx)
                == (
                    Route::Session(fixture.session_id.clone()),
                    Some(fixture.session_id.clone()),
                )
        });
        let (reused, dirty, body) = cx.read(|cx| {
            let memo = fixture.main_memo.read(cx);
            (
                fixture.app_entity.read(cx).editor.as_ref() == Some(&fixture.main_memo),
                memo.is_dirty(),
                memo.document_body().unwrap_or_default(),
            )
        });
        refuse_memo_saves(&fixture.runtime, false);
        cx.update(|cx| fixture.main_memo.update(cx, |memo, cx| memo.retry_save(cx)));
        wait_until(cx, |cx| {
            !cx.read(|cx| fixture.main_memo.read(cx).is_dirty())
        });
        let stored = stored_memo(&fixture.runtime, &fixture.session_id);
        close(fixture, cx);
        assert!(
            moved && still_mounted,
            "the move goes through with the memo still mounted"
        );
        assert!(notified, "a failure while the note is offscreen is shown");
        assert!(!refused, "the failure is shown once, not as a refusal too");
        assert!(newer_move, "the failure does not cancel a newer move");
        assert!(reused && dirty && body.contains("typed before an offscreen failure"));
        assert!(stored.contains("typed before an offscreen failure"));
    }

    #[gpui::test]
    fn a_save_failing_after_leaving_for_home_is_shown(cx: &mut gpui::TestAppContext) {
        fail_while_offscreen(crate::workspace::navigation::Route::Home, cx);
    }

    #[gpui::test]
    fn a_save_failing_after_leaving_for_templates_is_shown(cx: &mut gpui::TestAppContext) {
        fail_while_offscreen(crate::workspace::navigation::Route::Templates, cx);
    }

    fn input(
        fixture: &DetachedNoteFixture,
        cx: &mut gpui::TestAppContext,
        update: impl FnOnce(
            &mut crate::editor::EditorPane,
            &mut gpui::Window,
            &mut gpui::Context<crate::editor::EditorPane>,
        ) -> bool,
    ) -> bool {
        cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, cx| {
                fixture
                    .main_memo
                    .update(cx, |editor, cx| update(editor, window, cx))
            })
            .unwrap()
        })
    }

    fn compose(fixture: &DetachedNoteFixture, text: &str, cx: &mut gpui::TestAppContext) {
        input(fixture, cx, |editor, window, cx| {
            gpui::EntityInputHandler::replace_and_mark_text_in_range(
                editor, None, text, None, window, cx,
            );
            true
        });
    }

    fn composing(fixture: &DetachedNoteFixture, cx: &mut gpui::TestAppContext) -> bool {
        input(fixture, cx, |editor, window, cx| {
            gpui::EntityInputHandler::marked_text_range(editor, window, cx).is_some()
        })
    }

    fn commit(fixture: &DetachedNoteFixture, cx: &mut gpui::TestAppContext) {
        input(fixture, cx, |editor, window, cx| {
            gpui::EntityInputHandler::unmark_text(editor, window, cx);
            true
        });
    }

    fn quit_outcome(fixture: &DetachedNoteFixture, cx: &mut gpui::TestAppContext) -> bool {
        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit(cx))
        });
        wait_until(cx, |cx| {
            cx.read(|cx| {
                let app = fixture.app_entity.read(cx);
                app.drained || !app.closing
            })
        });
        cx.read(|cx| fixture.app_entity.read(cx).drained)
    }

    const QUIT_PAUSED_BY_PREEDIT: &str =
        "Quit paused: Finish composition and loading before flushing the editor";

    fn leave_during_preedit(
        destination: impl Fn(&SessionId) -> crate::workspace::navigation::Route,
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::workspace::navigation::Route;

        let fixture = open_app_with_detached_note(cx);
        let other = new_note(&fixture, "Other note");
        for jamo in ["ㅎ", "하", "한"] {
            compose(&fixture, jamo, cx);
        }
        let destination = destination(&other);
        let mounted = match &destination {
            Route::Session(id) => id.clone(),
            _ => fixture.session_id.clone(),
        };
        move_to(&fixture, destination.clone(), cx);
        wait_until(cx, |cx| shown(&fixture, cx).1 == Some(mounted.clone()));
        let moved = shown(&fixture, cx).0 == destination;
        let quit_while_composing = quit_outcome(&fixture, cx);
        let quit_notice =
            cx.read(|cx| crate::application::toasts::is_showing(QUIT_PAUSED_BY_PREEDIT, cx));
        move_to(&fixture, Route::Session(fixture.session_id.clone()), cx);
        wait_until(cx, |cx| {
            shown(&fixture, cx)
                == (
                    Route::Session(fixture.session_id.clone()),
                    Some(fixture.session_id.clone()),
                )
        });
        let kept = composing(&fixture, cx)
            && cx.read(|cx| {
                fixture
                    .main_memo
                    .read(cx)
                    .document_body()
                    .is_some_and(|body| body.contains('한'))
            });
        let unsaved = !stored_memo(&fixture.runtime, &fixture.session_id).contains('한');
        commit(&fixture, cx);
        wait_until(cx, |cx| {
            !cx.read(|cx| fixture.main_memo.read(cx).is_dirty())
        });
        let stored = stored_memo(&fixture.runtime, &fixture.session_id);
        let quit_after_commit = quit_outcome(&fixture, cx);
        close(fixture, cx);
        assert!(moved, "the move is not held by the preedit");
        assert!(!quit_while_composing && quit_notice, "quit refuses visibly");
        assert!(
            kept && unsaved,
            "returning shows the preedit, not committed or dropped"
        );
        assert!(stored.contains('한') && quit_after_commit);
    }

    #[gpui::test]
    fn leaving_for_home_during_a_korean_preedit_keeps_it(cx: &mut gpui::TestAppContext) {
        leave_during_preedit(|_| crate::workspace::navigation::Route::Home, cx);
    }

    #[gpui::test]
    fn opening_another_note_during_a_korean_preedit_keeps_it(cx: &mut gpui::TestAppContext) {
        leave_during_preedit(
            |other| crate::workspace::navigation::Route::Session(other.clone()),
            cx,
        );
    }

    fn quit_refused_while_another_note_opens(
        edit: impl FnOnce(&DetachedNoteFixture, &mut gpui::TestAppContext),
        cx: &mut gpui::TestAppContext,
    ) -> (bool, String) {
        use crate::workspace::navigation::Route;

        let fixture = open_app_with_detached_note(cx);
        let other = new_note(&fixture, "Other note");
        edit(&fixture, cx);
        move_to(&fixture, Route::Session(other.clone()), cx);
        let release = hold_queue(&fixture.runtime);
        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit(cx))
        });
        wait_until(cx, |cx| left(&fixture, &fixture.session_id, cx));
        release();
        wait_until(cx, |cx| !cx.read(|cx| fixture.app_entity.read(cx).closing));
        refuse_memo_saves(&fixture.runtime, false);
        move_to(&fixture, Route::Session(fixture.session_id.clone()), cx);
        wait_until(cx, |cx| {
            shown(&fixture, cx).1 == Some(fixture.session_id.clone())
        });
        commit(&fixture, cx);
        try_edit(fixture.main_window, &fixture.main_memo, " after quit", cx);
        cx.update(|cx| fixture.main_memo.update(cx, |memo, cx| memo.retry_save(cx)));
        wait_until(cx, |cx| {
            !cx.read(|cx| fixture.main_memo.read(cx).is_dirty())
        });
        let stored = stored_memo(&fixture.runtime, &fixture.session_id);
        let drained = quit_outcome(&fixture, cx);
        close(fixture, cx);
        (drained, stored)
    }

    #[gpui::test]
    fn a_quit_refused_while_another_note_opens_leaves_the_left_memo_editable(
        cx: &mut gpui::TestAppContext,
    ) {
        let (drained, stored) = quit_refused_while_another_note_opens(
            |fixture, cx| {
                refuse_memo_saves(&fixture.runtime, true);
                assert!(try_edit(
                    fixture.main_window,
                    &fixture.main_memo,
                    " first",
                    cx
                ));
            },
            cx,
        );
        assert!(drained && stored.contains("first") && stored.contains("after quit"));
    }

    #[gpui::test]
    fn a_quit_refused_by_a_preedit_while_another_note_opens_leaves_it_savable(
        cx: &mut gpui::TestAppContext,
    ) {
        let (drained, stored) = quit_refused_while_another_note_opens(
            |fixture, cx| {
                for jamo in ["ㅎ", "하", "한"] {
                    compose(fixture, jamo, cx);
                }
            },
            cx,
        );
        assert!(drained && stored.contains('한') && stored.contains("after quit"));
    }

    #[gpui::test]
    fn rapid_moves_keep_every_left_draft_until_quit_saves_them(cx: &mut gpui::TestAppContext) {
        use crate::workspace::navigation::Route;

        let fixture = open_app_with_detached_note(cx);
        let second = new_note(&fixture, "Second note");
        let third = new_note(&fixture, "Third note");
        refuse_memo_saves(&fixture.runtime, true);
        assert!(try_edit(
            fixture.main_window,
            &fixture.main_memo,
            " first-draft",
            cx
        ));
        move_to(&fixture, Route::Session(second.clone()), cx);
        let second_memo = {
            wait_until(cx, |cx| {
                cx.read(|cx| {
                    fixture
                        .app_entity
                        .read(cx)
                        .editor
                        .as_ref()
                        .is_some_and(|editor| {
                            editor.read(cx).init.session_id == second && editor.read(cx).is_loaded()
                        })
                })
            });
            cx.read(|cx| fixture.app_entity.read(cx).editor.clone().unwrap())
        };
        assert!(try_edit(
            fixture.main_window,
            &second_memo,
            " second-draft",
            cx
        ));
        move_to(&fixture, Route::Session(third.clone()), cx);
        wait_until(cx, |cx| {
            shown(&fixture, cx) == (Route::Session(third.clone()), Some(third.clone()))
        });
        let kept = left(&fixture, &fixture.session_id, cx)
            && left(&fixture, &second, cx)
            && cx.read(|cx| {
                fixture.main_memo.read(cx).is_dirty() && second_memo.read(cx).is_dirty()
            });
        refuse_memo_saves(&fixture.runtime, false);
        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit(cx))
        });
        wait_until(cx, |cx| {
            cx.read(|cx| {
                let app = fixture.app_entity.read(cx);
                app.drained || !app.closing
            })
        });
        let drained = cx.read(|cx| fixture.app_entity.read(cx).drained);
        let saved = cx
            .read(|cx| !fixture.main_memo.read(cx).is_dirty() && !second_memo.read(cx).is_dirty());
        let session = fixture.session_id.clone();
        let profile = close(fixture, cx);
        let (runtime, ready) = desktop_runtime::RuntimeHandle::start(desktop_runtime::Profile {
            database: profile.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let (first, second) = (
            stored_memo(&runtime, &session),
            stored_memo(&runtime, &second),
        );
        let _ = futures::executor::block_on(runtime.shutdown());
        assert!(kept, "every left draft is kept while its save fails");
        assert!(
            drained && saved,
            "quit saves every left draft before draining"
        );
        assert!(first.contains("first-draft") && second.contains("second-draft"));
    }

    #[gpui::test]
    fn quit_waits_for_a_left_memo_that_is_still_saving(cx: &mut gpui::TestAppContext) {
        use crate::workspace::navigation::Route;

        let fixture = open_app_with_detached_note(cx);
        let other = new_note(&fixture, "Other note");
        assert!(try_edit(
            fixture.main_window,
            &fixture.main_memo,
            " saved at quit",
            cx
        ));
        move_to(&fixture, Route::Session(other.clone()), cx);
        let release = hold_queue(&fixture.runtime);
        wait_until(cx, |cx| shown(&fixture, cx).1 == Some(other.clone()));
        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit(cx))
        });
        cx.run_until_parked();
        let waiting = cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            app.closing
                && !app.drained
                && app
                    .workspace
                    .read(cx)
                    .saving
                    .contains_key(&fixture.session_id)
        });
        release();
        wait_until(cx, |cx| {
            cx.read(|cx| {
                let app = fixture.app_entity.read(cx);
                app.drained || !app.closing
            })
        });
        let drained = cx.read(|cx| fixture.app_entity.read(cx).drained);
        let saved = !cx.read(|cx| fixture.main_memo.read(cx).is_dirty());
        let session = fixture.session_id.clone();
        let profile = close(fixture, cx);
        let (runtime, ready) = desktop_runtime::RuntimeHandle::start(desktop_runtime::Profile {
            database: profile.path().join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        let stored = stored_memo(&runtime, &session);
        let _ = futures::executor::block_on(runtime.shutdown());
        assert!(waiting, "quit waits on the left memo save");
        assert!(drained && saved && stored.contains("saved at quit"));
    }

    #[test]
    #[ignore = "opens a real dialog, so it needs a Windows desktop session (FAS-478)"]
    fn windows_quit_confirm_buttons_say_stop_and_quit_and_keep_recording() {
        use windows::{
            Win32::{
                Foundation::{HWND, LPARAM, WPARAM},
                UI::WindowsAndMessaging::{
                    BM_CLICK, EnumChildWindows, FindWindowW, GetClassNameW, GetWindowTextW,
                    PostMessageW,
                },
            },
            core::{BOOL, HSTRING, w},
        };

        unsafe extern "system" fn collect_button(hwnd: HWND, buttons: LPARAM) -> BOOL {
            let mut class = [0u16; 32];
            let len = unsafe { GetClassNameW(hwnd, &mut class) }.max(0) as usize;
            if String::from_utf16_lossy(&class[..len]) == "Button" {
                let mut text = [0u16; 128];
                let len = unsafe { GetWindowTextW(hwnd, &mut text) }.max(0) as usize;
                let buttons = unsafe { &mut *(buttons.0 as *mut Vec<(HWND, String)>) };
                buttons.push((hwnd, String::from_utf16_lossy(&text[..len])));
            }
            true.into()
        }

        let title = "A recording is in progress";
        for (pick, confirmed) in [("Stop and Quit", true), ("Keep Recording", false)] {
            let answer = std::thread::spawn(move || {
                futures::executor::block_on(alert(
                    title,
                    "Stop recording and quit? What was recorded is saved.",
                    Some(("Stop and Quit", "Keep Recording")),
                ))
            });
            let mut buttons = Vec::<(HWND, String)>::new();
            for _ in 0..200 {
                buttons.clear();
                if let Ok(dialog) = unsafe { FindWindowW(w!("#32770"), &HSTRING::from(title)) } {
                    let _ = unsafe {
                        EnumChildWindows(
                            Some(dialog),
                            Some(collect_button),
                            LPARAM(&mut buttons as *mut Vec<(HWND, String)> as isize),
                        )
                    };
                    if !buttons.is_empty() {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let mut labels: Vec<&str> = buttons.iter().map(|(_, label)| label.as_str()).collect();
            labels.sort_unstable();
            assert_eq!(labels, ["Keep Recording", "Stop and Quit"]);
            let (button, _) = buttons.iter().find(|(_, label)| label == pick).unwrap();
            unsafe { PostMessageW(Some(*button), BM_CLICK, WPARAM(0), LPARAM(0)) }.unwrap();
            assert_eq!(answer.join().unwrap(), confirmed, "clicked {pick}");
        }
    }

    #[gpui::test]
    fn quit_during_a_recording_keeps_it_unless_stopping_it_is_confirmed(
        cx: &mut gpui::TestAppContext,
    ) {
        let fixture = open_app_with_detached_note(cx);
        let mut gated = install_gated_capture(&fixture, cx);
        let _start = gated.capture.start(fixture.session_id.clone()).unwrap();
        wait_until(cx, |_| {
            gated
                .resolver_started_rx
                .try_recv()
                .ok()
                .flatten()
                .is_some()
        });
        wait_until(cx, |cx| {
            cx.read(|cx| fixture.app_entity.read(cx).recording_in_progress())
        });

        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit(cx));
        });
        wait_until(cx, |cx| {
            cx.read(|cx| fixture.app_entity.read(cx).lifecycle.quit_confirm.is_none())
        });
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            assert!(
                !app.closing && !app.drained,
                "keeping the recording must not start quitting"
            );
            assert!(
                app.recording_in_progress(),
                "keeping the recording must leave it running"
            );
        });

        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit_inner(cx));
        });
        if let Some(release) = gated.resolver_release_tx.take() {
            let _ = release.send(());
        }
        wait_until(cx, |cx| cx.read(|cx| fixture.app_entity.read(cx).drained));
        assert!(!cx.read(|cx| fixture.app_entity.read(cx).meeting_live()));
        let _ = cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, _| window.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn stop_and_quit_quits_once_the_recording_saves_without_waiting_for_a_tick(
        cx: &mut gpui::TestAppContext,
    ) {
        let _capture_lock =
            futures::executor::block_on(crate::meeting::capture::CAPTURE_TEST_LOCK.lock());
        let fixture = open_app_with_detached_note(cx);
        let session = fixture.session_id.clone();
        futures::executor::block_on(
            fixture.runtime
                .submit(|services| async move {
                    services
                        .executor
                        .execute(
                            "INSERT OR REPLACE INTO app_settings (id, value_json) VALUES ('current_stt_provider', '\"\"')".into(),
                            vec![],
                        )
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))
                })
                .unwrap()
                .receive(),
        )
        .unwrap();
        let provider_services = crate::meeting::config::ProviderServices {
            runtime: fixture.runtime.clone(),
            local: Arc::new(|_| {
                Box::pin(async { Err(ServiceError::Unsupported("No on-device engine.".into())) })
            }),
            on_device: Arc::new(|| Box::pin(async { Default::default() })),
        };
        let storage = Arc::new(super::super::ProfileStorage {
            root: fixture._profile.path().to_path_buf(),
            vault: fixture._profile.path().to_path_buf(),
        });
        let capture = crate::meeting::capture::CaptureService::spawn(
            fixture.runtime.clone(),
            Arc::new(grail_audio_mock::MockAudio::new(1)),
            storage,
            provider_services.start_resolver(),
        )
        .unwrap();
        let mut ready_rx = capture.devices().unwrap();
        wait_until(cx, |_| ready_rx.try_recv().is_ok());
        cx.update(|cx| {
            fixture.app_entity.update(cx, |app, _| {
                app.services.as_mut().unwrap().capture = capture.clone();
            });
            cx.global_mut::<crate::meeting::MeetingServices>().capture = capture.clone();
        });

        let mut start_rx = capture.start(session.clone()).unwrap();
        wait_until(cx, |cx| {
            fixture.app_entity.update(cx, |app, cx| app.native_tick(cx));
            matches!(start_rx.try_recv(), Ok(Ok(())))
        });
        wait_until(cx, |cx| {
            fixture.app_entity.update(cx, |app, cx| app.native_tick(cx));
            cx.read(|cx| {
                crate::meeting::live::LiveState::global(cx)
                    .unwrap()
                    .read(cx)
                    .session(&session)
                    .is_some_and(|live| live.live())
            })
        });

        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit_inner(cx));
        });
        wait_until(cx, |cx| {
            cx.executor().advance_clock(Duration::from_millis(10));
            cx.read(|cx| {
                let app = fixture.app_entity.read(cx);
                app.drained || !app.closing
            })
        });
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            assert!(
                app.drained,
                "a confirmed Stop and Quit must quit once the recording is saved"
            );
            assert!(!app.meeting_live());
        });
        let _ = cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, _| window.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn a_locked_app_replaces_the_detached_note_window_title(cx: &mut gpui::TestAppContext) {
        let fixture = open_app_with_detached_note(cx);
        let title = |cx: &mut gpui::TestAppContext| {
            gpui::VisualTestContext::from_window(fixture.detached_window, cx).window_title()
        };
        assert_eq!(title(cx).as_deref(), Some("Quit drain note"));

        let approve = cx.update(crate::application::lock::lock_for_test);
        cx.run_until_parked();
        assert_eq!(title(cx).as_deref(), Some("Grail"));

        approve.store(true, std::sync::atomic::Ordering::SeqCst);
        cx.update(|cx| crate::application::lock::unlock_app(cx).detach());
        cx.run_until_parked();
        assert_eq!(title(cx).as_deref(), Some("Quit drain note"));

        let _ = cx.update(|cx| {
            let _ = cx.update_window(fixture.detached_window, |_, win, _| win.remove_window());
            cx.update_window(fixture.main_window, |_, win, _| win.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn a_locked_app_keeps_the_recording_title_out_of_the_tray(cx: &mut gpui::TestAppContext) {
        let fixture = open_app_with_detached_note(cx);
        let mut gated = install_gated_capture(&fixture, cx);
        let _start = gated.capture.start(fixture.session_id.clone()).unwrap();
        let tray_title = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                fixture.app_entity.update(cx, |app, cx| {
                    app.native_tick(cx);
                    app.tray_model(cx).title
                })
            })
        };
        wait_until(cx, |cx| {
            tray_title(cx).as_deref() == Some("Quit drain note")
        });

        let approve = cx.update(crate::application::lock::lock_for_test);
        cx.run_until_parked();
        assert_eq!(tray_title(cx), None);

        approve.store(true, std::sync::atomic::Ordering::SeqCst);
        cx.update(|cx| crate::application::lock::unlock_app(cx).detach());
        cx.run_until_parked();
        assert_eq!(tray_title(cx).as_deref(), Some("Quit drain note"));

        if let Some(release) = gated.resolver_release_tx.take() {
            let _ = release.send(());
        }
        wait_until(cx, |cx| {
            cx.read(|cx| !fixture.app_entity.read(cx).recording_in_progress())
        });
        let _ = cx.update(|cx| {
            let _ = cx.update_window(fixture.detached_window, |_, win, _| win.remove_window());
            cx.update_window(fixture.main_window, |_, win, _| win.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn floating_bar_stays_closed_while_quit_hides_windows(cx: &mut gpui::TestAppContext) {
        let fixture = open_app_with_detached_note(cx);
        let activate = |window: gpui::AnyWindowHandle, cx: &mut gpui::TestAppContext| {
            let _ = cx.update(|cx| cx.update_window(window, |_, win, _| win.activate_window()));
            cx.run_until_parked();
        };
        activate(fixture.main_window, cx);
        cx.update(|cx| {
            let live = fixture.app_entity.read(cx).meeting_host.live().clone();
            live.update(cx, |state, cx| {
                state.set(
                    Some(crate::meeting::live::LiveMeeting::new(
                        fixture.session_id.clone(),
                        crate::meeting::live::SessionMode::Active,
                    )),
                    cx,
                );
            });
        });
        cx.run_until_parked();

        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.hide_windows_for_quit(cx));
        });
        activate(fixture.detached_window, cx);
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            assert!(!app.main_window_active);
            assert!(
                !app.meeting_host.floating_open(),
                "quit keeps the floating bar closed while it hides windows"
            );
        });

        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.show_windows_after_quit_stopped(cx));
        });
        activate(fixture.detached_window, cx);
        cx.read(|cx| assert!(fixture.app_entity.read(cx).meeting_host.floating_open()));
        let _ = cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, _| window.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn quit_drain_timing_out_before_the_runtime_reports_draining_keeps_quitting(
        cx: &mut gpui::TestAppContext,
    ) {
        use futures::channel::oneshot;

        let fixture = open_app_with_detached_note(cx);
        let (started_tx, started_rx) = oneshot::channel::<()>();
        let (release_tx, release_rx) = oneshot::channel::<()>();
        let held = fixture
            .runtime
            .submit(move |_| async move {
                let _ = started_tx.send(());
                let _ = release_rx.await;
                Ok(())
            })
            .unwrap();
        futures::executor::block_on(started_rx).unwrap();

        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit_inner(cx));
        });
        wait_until(cx, |cx| {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.read(|cx| fixture.app_entity.read(cx).drain_timed_out)
        });
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            assert!(
                !app.shutdown_begun(),
                "the runtime still reports Ready while its queue finishes an operation"
            );
            assert!(app.closing, "a started drain must not hand editing back");
        });

        let _ = release_tx.send(());
        futures::executor::block_on(held.receive()).unwrap();
        wait_until(cx, |cx| cx.read(|cx| fixture.app_entity.read(cx).drained));
        let _ = cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, _| window.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn quit_past_the_capture_cap_still_keeps_an_unsaved_title(cx: &mut gpui::TestAppContext) {
        let fixture = open_app_with_detached_note(cx);
        let mut gated = install_gated_capture(&fixture, cx);
        let _start = gated.capture.start(fixture.session_id.clone()).unwrap();
        wait_until(cx, |cx| {
            cx.read(|cx| fixture.app_entity.read(cx).recording_in_progress())
        });
        let note = cx.read(|cx| {
            fixture
                .app_entity
                .read(cx)
                .workspace
                .read(cx)
                .note()
                .clone()
        });
        cx.update(|cx| {
            note.update(cx, |note, cx| {
                note.edit_title_draft("Unsaved title".into(), cx)
            });
        });
        change_title_elsewhere(&fixture, "Renamed elsewhere");

        cx.update(|cx| {
            fixture
                .app_entity
                .update(cx, |app, cx| app.request_quit_inner(cx));
        });
        wait_until(cx, |cx| {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.read(|cx| !fixture.app_entity.read(cx).closing)
        });
        cx.read(|cx| {
            let app = fixture.app_entity.read(cx);
            assert!(!app.drained, "an unsaved title must stop the quit");
            assert!(
                !app.lifecycle.quit_hidden,
                "a stopped quit must show its windows again"
            );
            assert!(note.read(cx).has_unsaved_title(cx));
        });

        if let Some(release) = gated.resolver_release_tx.take() {
            let _ = release.send(());
        }
        wait_until(cx, |cx| {
            !cx.read(|cx| fixture.app_entity.read(cx).meeting_live())
        });
        let _ = cx.update(|cx| {
            cx.update_window(fixture.main_window, |_, window, _| window.remove_window())
        });
        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn note_editor_manual_generate_summary_saves_the_summary(cx: &mut gpui::TestAppContext) {
        use futures::StreamExt as _;

        struct ManualSummaryProvider;
        impl crate::meeting::ai::ProviderAdapter for ManualSummaryProvider {
            fn stream(
                &self,
                _request: crate::meeting::ai::Request,
            ) -> futures::future::BoxFuture<
                'static,
                desktop_runtime::Result<
                    futures::stream::BoxStream<
                        'static,
                        desktop_runtime::Result<crate::meeting::ai::ProviderEvent>,
                    >,
                >,
            > {
                Box::pin(async {
                    Ok(
                        futures::stream::iter(vec![Ok(crate::meeting::ai::ProviderEvent::Text(
                            "# Summary\n\nCustomer agreed to pilot.".into(),
                        ))])
                        .boxed(),
                    )
                })
            }
        }

        let fixture = open_app_with_detached_note(cx);
        let sid = fixture.session_id.clone();
        let sentence = "We reviewed the enterprise security checklist and confirmed the pilot launch timeline with legal and engineering leads across all regions for next week and agreed to notify customer teams immediately after sign-off.";
        let transcript_words = json!(
            sentence
                .split(' ')
                .enumerate()
                .map(|(index, word)| json!({
                    "id": format!("mw-{index}"),
                    "text": word,
                    "start_ms": (index as i64) * 200,
                    "end_ms": (index as i64) * 200 + 150,
                    "channel": 0
                }))
                .collect::<Vec<_>>()
        )
        .to_string();

        futures::executor::block_on(
            fixture
                .runtime
                .service(move |services| async move {
                    services
                        .executor
                        .execute(
                            "DELETE FROM session_documents WHERE id = 'quit-summary'".into(),
                            vec![],
                        )
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
                    services
                        .executor
                        .execute(
                            "INSERT INTO transcripts (id, session_id, words_json) VALUES ('t-manual', ?, ?)"
                                .into(),
                            vec![json!(sid), json!(transcript_words)],
                        )
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
                    services
                        .executor
                        .execute(
                            "INSERT OR REPLACE INTO app_settings (id, value_json)
                             VALUES ('current_llm_provider', '\"claude_code\"'),
                                    ('current_llm_model', '\"sonnet\"')"
                                .into(),
                            vec![],
                        )
                        .await
                        .map_err(|error| ServiceError::Failed(error.to_string().into()))?;
                    Ok(())
                })
                .unwrap()
                .receive(),
        )
        .unwrap();

        cx.update(|cx| {
            let ai = Arc::new(
                crate::meeting::ai::AiServices::new(
                    fixture.runtime.clone(),
                    Arc::new(|_| {
                        let provider: Arc<dyn crate::meeting::ai::ProviderAdapter> =
                            Arc::new(ManualSummaryProvider);
                        Box::pin(async move { Ok(provider) })
                    }),
                    Arc::new(|_| false),
                )
                .unwrap(),
            );
            cx.set_global(crate::meeting::ai_view::AiViewServices { ai });
        });

        let note = cx.read(|cx| {
            fixture
                .app_entity
                .read(cx)
                .workspace
                .read(cx)
                .note()
                .clone()
        });
        note.update(cx, |note, cx| note.generate_summary(None, None, cx));

        wait_until(cx, |cx| {
            cx.executor().advance_clock(Duration::from_millis(5));
            let sid = fixture.session_id.clone();
            futures::executor::block_on(
                fixture
                    .runtime
                    .read(CancellationToken::new(), move |services| async move {
                        services
                            .executor
                            .execute(
                                "SELECT body FROM session_documents
                                 WHERE session_id = ? AND kind IN ('summary', 'template_output') AND deleted_at IS NULL"
                                    .into(),
                                vec![json!(sid)],
                            )
                            .await
                            .map_err(|error| ServiceError::Failed(error.to_string().into()))
                    })
                    .unwrap()
                    .receive(),
            )
            .is_ok_and(|rows| {
                rows.iter().any(|row| {
                    row["body"]
                        .as_str()
                        .is_some_and(|body| body.contains("Customer agreed to pilot"))
                })
            })
        });

        let _ = futures::executor::block_on(fixture.runtime.shutdown());
    }

    #[gpui::test]
    fn hiding_main_window_cancels_shortcut_capture_and_resumes_recording_shortcut(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::{cell::RefCell, rc::Rc, sync::Mutex};

        use crate::{
            native_events::NativeEvent,
            platform::shortcuts::Shortcut,
            recording_shortcut::{
                RecordingPort, RecordingShortcut, RecordingShortcutStatus, ShortcutBackend,
                ShortcutHub,
            },
        };

        type RecordedBindings = Vec<(String, String)>;

        #[derive(Clone, Default)]
        struct SpyBackend {
            calls: Arc<Mutex<Vec<RecordedBindings>>>,
        }

        impl SpyBackend {
            fn last(&self) -> Option<RecordedBindings> {
                self.calls.lock().unwrap().last().cloned()
            }
        }

        impl ShortcutBackend for SpyBackend {
            fn replace(&mut self, bindings: &[Shortcut]) -> desktop_runtime::Result<()> {
                self.calls.lock().unwrap().push(
                    bindings
                        .iter()
                        .map(|b| (b.id.to_string(), b.accelerator.to_string()))
                        .collect(),
                );
                Ok(())
            }
        }

        crate::platform::os::go_headless();
        cx.executor().allow_parking();
        cx.update(crate::ui::theme::UiFonts::init);
        let _quit_guard = QUIT_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());

        let profile = tempfile::tempdir().unwrap();
        let (runtime, ready) = crate::runtime_bridge::start(desktop_runtime::Profile {
            database: profile.path().join("library.sqlite"),
        })
        .unwrap();
        let mut state = runtime.state();
        while matches!(
            *state.borrow_and_update(),
            desktop_runtime::RuntimeState::Starting
        ) {
            futures::executor::block_on(state.changed()).unwrap();
        }
        futures::executor::block_on(async {
            let watch = crate::product::settings::watch(&runtime)
                .unwrap()
                .receive()
                .await
                .unwrap();
            let snapshot =
                crate::product::settings::decode(&watch.snapshots.borrow().rows).unwrap();
            let _ = watch.unsubscribe().await;
            crate::product::settings::save(
                &runtime,
                "recording_shortcut".into(),
                snapshot["recording_shortcut"].clone(),
                serde_json::json!("Control+Alt+KeyR"),
            )
            .unwrap()
            .receive()
            .await
            .unwrap();
        });

        let rt = runtime.clone();
        let root_path = profile.path().to_path_buf();
        let window = cx.add_window(|window, cx| {
            ApplicationView::new(
                rt,
                ready,
                crate::launch::Storage {
                    channel: None,
                    root: root_path.clone(),
                    database_dir: root_path.clone(),
                    pointer: Some(root_path.join("storage.json")),
                },
                window,
                cx,
            )
        });
        let main_window: gpui::AnyWindowHandle = window.into();
        let app = window.update(cx, |_, _, cx| cx.entity()).unwrap();

        wait_until(cx, |cx| {
            cx.executor().advance_clock(Duration::from_millis(5));
            cx.read(|cx| app.read(cx).native_ready())
        });

        let recording_status = cx.read(|cx| RecordingShortcutStatus::global(cx).unwrap());
        let backend = SpyBackend::default();
        let hub = Rc::new(RefCell::new(ShortcutHub::new(backend.clone())));
        let spy_controller = cx.new(|cx| {
            RecordingShortcut::new(
                runtime.clone(),
                Box::new(RecordingPort::new(hub)),
                recording_status.clone(),
                cx,
            )
        });
        wait_until(cx, |_| {
            backend.last().as_deref()
                == Some(&[("record".to_owned(), "Control+Alt+KeyR".to_owned())])
        });

        let _ = cx.update(|cx| {
            cx.update_window(main_window, |_, window, cx| {
                app.update(cx, |app, cx| {
                    app.open_product(crate::contracts::ProductRoute::Settings, window, cx);
                    if let Some(product) = &app.product {
                        product.update(cx, |product, cx| {
                            product.navigate_section("shortcuts", cx);
                            product.start_recording_shortcut_capture(cx);
                        });
                    }
                });
            })
        });
        wait_until(cx, |_| backend.last().as_deref() == Some(&[]));
        cx.read(|cx| {
            assert!(recording_status.read(cx).capturing_shortcut);
            let product = app.read(cx).product.as_ref().unwrap().read(cx);
            assert_eq!(product.active_section(), "shortcuts");
            assert!(product.is_capturing_shortcut(cx));
        });

        let _ = cx.update(|cx| {
            cx.update_window(main_window, |_, window, cx| {
                app.update(cx, |app, cx| {
                    app.native_event(NativeEvent::Action(TrayAction::Hide), window, cx);
                });
            })
        });
        wait_until(cx, |_| {
            backend.last().as_deref()
                == Some(&[("record".to_owned(), "Control+Alt+KeyR".to_owned())])
        });
        cx.read(|cx| {
            assert!(!recording_status.read(cx).capturing_shortcut);
            let product = app.read(cx).product.as_ref().unwrap().read(cx);
            assert_eq!(product.active_section(), "shortcuts");
            assert!(!product.is_capturing_shortcut(cx));
        });

        drop(spy_controller);
        let _ =
            cx.update(|cx| cx.update_window(main_window, |_, window, _| window.remove_window()));
        let _ = futures::executor::block_on(runtime.shutdown());
    }
}
