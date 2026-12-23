use std::sync::Mutex;

use desktop_runtime::{Profile, Result, RuntimeHandle, ServiceError};
use futures::future::BoxFuture;
use gpui::{AppContext as _, Role, px, size};

use super::*;
use crate::{
    meeting::config::{OnDeviceStatus, ProviderServices},
    product::{providers::TranscriptionModel, services::Panel},
    ui::a11y::TestA11yWindow,
};

const DEFAULT_MODEL: &str = "whisper-small";
const DEFAULT_LABEL: &str = "Whisper Small (Multilingual)";

/// Answers onboarding completion with the queued results, in order.
struct Completion(Mutex<Vec<Result<Outcome>>>);

impl ProductServices for Completion {
    fn load(&self, surface: Surface, _: Request) -> BoxFuture<'static, Result<Panel>> {
        panic!("onboarding loaded {surface:?}")
    }

    fn perform(
        &self,
        surface: Surface,
        _: Request,
        mutation: Mutation,
    ) -> BoxFuture<'static, Result<Outcome>> {
        assert_eq!(surface, Surface::Onboarding);
        assert_eq!(mutation.operation.action, Action::CompleteOnboarding);
        let result = self.0.lock().unwrap().remove(0);
        Box::pin(async move { result })
    }
}

struct Fixture {
    window: TestA11yWindow<OnboardingView>,
    on_device: Arc<Mutex<OnDeviceStatus>>,
    downloads: Arc<Mutex<Vec<String>>>,
    events: Arc<Mutex<Vec<ProductEvent>>>,
    runtime: RuntimeHandle,
    _directory: tempfile::TempDir,
}

fn fixture(completion: Vec<Result<Outcome>>, installed: &[&str]) -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let (runtime, ready) = RuntimeHandle::start(Profile {
        database: directory.path().join("library.sqlite"),
    })
    .unwrap();
    futures::executor::block_on(ready.receive()).unwrap();
    let on_device = Arc::new(Mutex::new(OnDeviceStatus {
        installed_stt_models: installed.iter().map(|model| (*model).into()).collect(),
        ..Default::default()
    }));
    let providers = ProviderServices {
        runtime: runtime.clone(),
        local: Arc::new(|_| Box::pin(async { Err(ServiceError::Closed) })),
        on_device: Arc::new({
            let on_device = on_device.clone();
            move || {
                let status = on_device.lock().unwrap().clone();
                Box::pin(async move { status })
            }
        }),
    };
    let services: Arc<dyn ProductServices> = Arc::new(Completion(Mutex::new(completion)));
    let downloads = Arc::new(Mutex::new(Vec::new()));
    let window = TestA11yWindow::open(
        size(px(910.), px(900.)),
        |cx| cx.set_global(crate::i18n::LocaleState::default()),
        {
            let downloads = downloads.clone();
            move |window, cx| {
                let transcription = cx.new(|cx| ProviderView::new(providers.clone(), cx));
                let summaries = cx.new(|cx| ProviderView::new(providers, cx));
                cx.subscribe(
                    &transcription,
                    move |_, _, crate::product::providers::DownloadModel(model), _| {
                        downloads.lock().unwrap().push(model.clone())
                    },
                )
                .detach();
                let mut view = OnboardingView::new(services, transcription, summaries, window, cx);
                view.claude_installed = || false;
                view.check_claude(cx);
                view
            }
        },
    );
    let view = window.update_view(|_, _, cx| cx.entity());
    let events = Arc::new(Mutex::new(Vec::new()));
    window.app.update(|cx| {
        let events = events.clone();
        cx.subscribe(&view, move |_, event: &ProductEvent, _| {
            events.lock().unwrap().push(event.clone())
        })
        .detach()
    });
    let fixture = Fixture {
        window,
        on_device,
        downloads,
        events,
        runtime,
        _directory: directory,
    };
    fixture.settle();
    fixture
}

impl Fixture {
    fn model(&self) -> TranscriptionModel {
        self.window
            .update_view(|view, _, cx| view.transcription.read(cx).transcription_model())
    }

    fn settle(&self) {
        for _ in 0..400 {
            self.window.platform.dispatcher.run_until_parked();
            if self.model() != TranscriptionModel::Loading {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the transcription model did not load");
    }

    fn press(&self, name: &str) {
        self.window
            .press(self.window.draw_tree().find(Role::Button, name).id);
    }

    fn shutdown(self) {
        futures::executor::block_on(self.runtime.shutdown()).unwrap();
    }
}

#[test]
fn a_downloaded_default_model_is_ready() {
    let fixture = fixture(Vec::new(), &[DEFAULT_MODEL]);
    assert_eq!(
        fixture.model(),
        TranscriptionModel::Ready {
            label: DEFAULT_LABEL.into()
        }
    );
    let tree = fixture.window.draw_tree();
    tree.find(Role::Heading, "Transcription");
    tree.find(
        Role::Status,
        &format!("{DEFAULT_LABEL} is downloaded and ready."),
    );
    assert!(
        tree.try_find(Role::Button, &format!("Download {DEFAULT_LABEL}"))
            .is_none()
    );
    fixture.shutdown();
}

#[test]
fn a_missing_default_model_downloads_then_becomes_ready() {
    use grail_model_downloader::DownloadStatus;

    let fixture = fixture(Vec::new(), &[]);
    assert_eq!(
        fixture.model(),
        TranscriptionModel::NotDownloaded {
            model: DEFAULT_MODEL.into(),
            label: DEFAULT_LABEL.into()
        }
    );
    assert!(
        fixture
            .window
            .draw_tree()
            .try_find(
                Role::Status,
                &format!("{DEFAULT_LABEL} is downloaded and ready.")
            )
            .is_none()
    );
    fixture.press(&format!("Download {DEFAULT_LABEL}"));
    assert_eq!(*fixture.downloads.lock().unwrap(), [DEFAULT_MODEL]);

    fixture
        .on_device
        .lock()
        .unwrap()
        .stt_downloads
        .insert(DEFAULT_MODEL.into(), DownloadStatus::Downloading(42));
    fixture
        .window
        .platform
        .dispatcher
        .advance_clock(std::time::Duration::from_secs(1));
    fixture.settle();
    let tree = fixture.window.draw_tree();
    tree.find(Role::Status, &format!("Downloading {DEFAULT_LABEL}: 42%"));
    assert!(
        tree.try_find(Role::Button, &format!("Download {DEFAULT_LABEL}"))
            .is_none()
    );

    {
        let mut on_device = fixture.on_device.lock().unwrap();
        on_device
            .stt_downloads
            .insert(DEFAULT_MODEL.into(), DownloadStatus::Completed);
        on_device.installed_stt_models.insert(DEFAULT_MODEL.into());
    }
    fixture
        .window
        .platform
        .dispatcher
        .advance_clock(std::time::Duration::from_secs(1));
    for _ in 0..400 {
        fixture.settle();
        if matches!(fixture.model(), TranscriptionModel::Ready { .. }) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    fixture.window.draw_tree().find(
        Role::Status,
        &format!("{DEFAULT_LABEL} is downloaded and ready."),
    );
    fixture.shutdown();
}

#[test]
fn missing_claude_code_explains_the_install_and_checks_again() {
    let fixture = fixture(Vec::new(), &[DEFAULT_MODEL]);
    let tree = fixture.window.draw_tree();
    tree.find(Role::Heading, "Summaries");
    tree.find(Role::Status, claude_code::NOT_INSTALLED);
    assert_eq!(
        tree.root().items(Role::ComboBox).len(),
        1,
        "only the transcription model picker shows"
    );

    fixture.press("Check again");
    fixture
        .window
        .draw_tree()
        .find(Role::Status, claude_code::NOT_INSTALLED);

    fixture
        .window
        .update_view(|view, _, _| view.claude_installed = || true);
    fixture.press("Check again");
    let tree = fixture.window.draw_tree();
    tree.find(Role::Status, "Claude Code is installed and ready.");
    assert!(
        tree.try_find(Role::Status, claude_code::NOT_INSTALLED)
            .is_none()
    );
    assert!(tree.try_find(Role::Button, "Check again").is_none());
    assert_eq!(
        tree.root().items(Role::ComboBox).len(),
        2,
        "the Claude model picker shows"
    );
    fixture.shutdown();
}

#[test]
fn finishing_opens_the_meeting_list_without_claude_code() {
    let fixture = fixture(
        vec![
            Err(ServiceError::Failed("disk full".into())),
            Ok(Outcome::Refresh),
        ],
        &[],
    );
    fixture.press("Open Grail");
    fixture
        .window
        .draw_tree()
        .find(Role::Alert, "Couldn't open Grail. Please try again.");
    assert!(fixture.events.lock().unwrap().is_empty());

    fixture.press("Open Grail");
    let events = fixture.events.lock().unwrap().clone();
    assert!(matches!(
        events.as_slice(),
        [ProductEvent::NavigateWorkspace]
    ));
    assert!(
        fixture
            .window
            .draw_tree()
            .try_find(Role::Alert, "Couldn't open Grail. Please try again.")
            .is_none()
    );
    fixture.shutdown();
}
