use gpui::{App, SharedString};

use crate::application::toasts::{self, Toast};
use crate::recording_shortcut::RecordingShortcutStatus;

const ID: &str = "recording-shortcut-failed";

pub fn failed(message: SharedString, cx: &mut App) {
    let retry = crate::i18n::t_resolved("Retry setup", cx);
    let condition = message.clone();
    toasts::show(
        Toast::error(message)
            .id(ID)
            .keep_on_action()
            .localized_action(retry, move |_, cx| {
                if let Some(status) = RecordingShortcutStatus::global(cx)
                    && status.read(cx).error.as_ref() == Some(&condition)
                {
                    status.update(cx, |status, cx| status.retry(cx));
                }
            }),
        cx,
    );
}

pub fn recovered(cx: &mut App) {
    toasts::dismiss(ID, cx);
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::TestAppContext;

    use super::*;

    const UNAVAILABLE: &str = "Global shortcuts are unavailable in this desktop session.";

    fn fail(message: &str, cx: &mut gpui::VisualTestContext) {
        let message = SharedString::from(message.to_owned());
        cx.update(|_, cx| {
            RecordingShortcutStatus::global(cx)
                .unwrap()
                .update(cx, |status, _| status.error = Some(message.clone()));
            failed(message, cx);
        });
    }

    fn recover(cx: &mut gpui::VisualTestContext) {
        cx.update(|_, cx| {
            RecordingShortcutStatus::global(cx)
                .unwrap()
                .update(cx, |status, _| status.error = None);
            recovered(cx);
        });
    }

    fn showing(cx: &mut gpui::VisualTestContext) -> bool {
        cx.update(|_, cx| toasts::is_showing(ID, cx))
    }

    #[gpui::test]
    fn a_registration_failure_shows_a_retry_toast_until_it_recovers(cx: &mut TestAppContext) {
        let retries = Rc::new(RefCell::new(0));
        let recording = cx.update(|cx| {
            toasts::install(cx);
            RecordingShortcutStatus::install(cx)
        });
        let log = retries.clone();
        let _recording = cx.update(|cx| {
            cx.subscribe(&recording, move |_, request, _| {
                let crate::recording_shortcut::RecordingStatusRequest::Retry = request;
                *log.borrow_mut() += 1;
            })
        });
        let cx = cx.add_empty_window();

        fail(UNAVAILABLE, cx);
        assert!(showing(cx));
        assert!(cx.update(|window, cx| toasts::trigger_action(ID, window, cx)));
        assert_eq!(*retries.borrow(), 1);
        assert!(showing(cx), "it stays open while retrying");
        fail(UNAVAILABLE, cx);
        assert!(showing(cx), "a failed retry keeps the toast");
        recover(cx);
        assert!(!showing(cx));

        fail(UNAVAILABLE, cx);
        cx.update(|_, cx| toasts::dismiss(ID, cx));
        assert!(!showing(cx));
        fail(UNAVAILABLE, cx);
        assert!(
            showing(cx),
            "a retry that fails again after dismissal shows the toast again"
        );
    }
}
