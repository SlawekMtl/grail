use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    sync::{Arc, Mutex, mpsc},
};

use desktop_runtime::Result;
use futures::StreamExt;
use gpui::{
    Action, App, Application, KeyBinding, KeyBindingContextPredicate, Keystroke, Menu, MenuItem,
    OsAction, SharedString, Subscription, WindowHandle,
};

use crate::{
    application::ApplicationView,
    platform::{
        deeplinks::NativeDeepLinks,
        shortcuts::NativeShortcuts,
        tray::{NativeTray, TrayAction, TrayAdapter, TrayModel},
    },
    recording_shortcut::{RecordingHotkeys, ShortcutHub},
    zoom,
};

gpui::actions!(
    native,
    [
        About,
        Settings,
        HideApp,
        HideOthers,
        ShowAll,
        Quit,
        NewNote,
        Undo,
        Redo,
        Cut,
        Copy,
        Paste,
        SelectAll,
        ActualSize,
        ZoomIn,
        ZoomOut,
        ToggleFullScreen,
        Minimize,
        Zoom,
        ReportBug,
        SuggestFeature,
    ]
);

const MENU_ONLY: &str = "GrailAppMenu";
const FEEDBACK_URL: &str = "https://anarlog.so/discord";

pub enum NativeEvent {
    Action(TrayAction),
    NewNote,
    About,
    Quit,
    DeepLink { id: u64, raw: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuState {
    pub fullscreen: bool,
    pub locale: &'static str,
}

pub fn app_menus(state: &MenuState) -> Vec<Menu> {
    let tr = |msgid: &'static str| crate::i18n::t_for_shared(state.locale, msgid);
    let menu = |name: SharedString, items: Vec<MenuItem>| Menu {
        name,
        items,
        disabled: false,
    };
    vec![
        menu(
            SharedString::new_static("Grail"),
            vec![
                MenuItem::action(tr("About Grail"), About),
                MenuItem::action(tr("Settings"), Settings),
                MenuItem::separator(),
                MenuItem::os_submenu(tr("Services"), gpui::SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action(tr("Hide Grail"), HideApp),
                MenuItem::action(tr("Hide Others"), HideOthers),
                MenuItem::action(tr("Show All"), ShowAll),
                MenuItem::separator(),
                MenuItem::action(tr("Quit"), Quit),
            ],
        ),
        menu(tr("File"), vec![MenuItem::action(tr("New Note"), NewNote)]),
        menu(
            tr("Edit"),
            vec![
                MenuItem::os_action(tr("Undo"), Undo, OsAction::Undo),
                MenuItem::os_action(tr("Redo"), Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action(tr("Cut"), Cut, OsAction::Cut),
                MenuItem::os_action(tr("Copy"), Copy, OsAction::Copy),
                MenuItem::os_action(tr("Paste"), Paste, OsAction::Paste),
                MenuItem::os_action(tr("Select All"), SelectAll, OsAction::SelectAll),
            ],
        ),
        menu(
            tr("View"),
            vec![
                MenuItem::action(tr("Actual Size"), ActualSize),
                MenuItem::action(tr("Zoom In"), ZoomIn),
                MenuItem::action(tr("Zoom Out"), ZoomOut),
                MenuItem::separator(),
                MenuItem::action(
                    tr(if state.fullscreen {
                        "Exit Full Screen"
                    } else {
                        "Enter Full Screen"
                    }),
                    ToggleFullScreen,
                ),
            ],
        ),
        menu(
            tr("Window"),
            vec![
                MenuItem::action(tr("Minimize"), Minimize),
                MenuItem::action(tr("Zoom"), Zoom),
            ],
        ),
        menu(
            tr("Help"),
            vec![
                MenuItem::action(tr("Report Bug"), ReportBug),
                MenuItem::action(tr("Suggest Feature"), SuggestFeature),
            ],
        ),
    ]
}

fn menu_bindings() -> Vec<KeyBinding> {
    let only = Some(MENU_ONLY);
    vec![
        KeyBinding::new("cmd-q", Quit, only),
        KeyBinding::new("cmd-h", HideApp, only),
        KeyBinding::new("alt-cmd-h", HideOthers, only),
        KeyBinding::new("cmd-z", Undo, only),
        KeyBinding::new("cmd-shift-z", Redo, only),
        KeyBinding::new("cmd-x", Cut, only),
        KeyBinding::new("cmd-c", Copy, only),
        KeyBinding::new("cmd-v", Paste, only),
        KeyBinding::new("cmd-a", SelectAll, only),
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, only),
        KeyBinding::new("cmd-m", Minimize, only),
    ]
}

pub fn workspace_bindings(cx: &App) -> Vec<KeyBinding> {
    use crate::workspace::{
        GoBack, GoForward, KEY_CONTEXT, OpenPicker, StartMeeting, ToggleSidebar,
    };
    let context = Some(Rc::new(KeyBindingContextPredicate::Identifier(
        KEY_CONTEXT.into(),
    )));
    let bindings: [(&str, Box<dyn Action>); 7] = [
        ("secondary-n", Box::new(NewNote)),
        ("secondary-shift-n", Box::new(StartMeeting)),
        ("secondary-k", Box::new(OpenPicker)),
        ("secondary-,", Box::new(Settings)),
        ("secondary-\\", Box::new(ToggleSidebar)),
        ("secondary-[", Box::new(GoBack)),
        ("secondary-]", Box::new(GoForward)),
    ];
    bindings
        .into_iter()
        .map(|(keys, action)| {
            KeyBinding::load(keys, action, context.clone(), false, None, cx)
                .expect("workspace shortcuts parse")
        })
        .collect()
}

fn quit_bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("ctrl-q", Quit, None)]
}

fn zoom_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("cmd-+", ZoomIn, None),
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("ctrl-+", ZoomIn, None),
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-_", ZoomOut, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("ctrl-_", ZoomOut, None),
        KeyBinding::new("cmd-0", ActualSize, None),
        KeyBinding::new("ctrl-0", ActualSize, None),
    ]
}

fn on_active_window(cx: &mut App, command: impl FnOnce(&mut gpui::Window, &mut App) + 'static) {
    cx.defer(move |cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, cx| command(window, cx));
        }
    });
}

fn replay(cx: &mut App, keystroke: &'static str) {
    on_active_window(cx, move |window, cx| {
        if let Ok(keystroke) = Keystroke::parse(keystroke) {
            window.dispatch_keystroke(keystroke, cx);
        }
    });
}

#[derive(Clone)]
pub struct NativeEvents {
    sender: mpsc::SyncSender<NativeEvent>,
    receiver: Arc<Mutex<mpsc::Receiver<NativeEvent>>>,
    links: NativeDeepLinks,
    quits: futures::channel::mpsc::UnboundedSender<()>,
    quit_requests: Arc<Mutex<Option<futures::channel::mpsc::UnboundedReceiver<()>>>>,
}

pub struct NativeHandles {
    pub tray: Option<NativeTray>,
    _shortcuts: Option<Rc<RefCell<ShortcutHub<NativeShortcuts>>>>,
    menus: Rc<RefCell<Option<MenuState>>>,
    _locale_subscription: Option<Subscription>,
    waiting: Waiting,
}

impl NativeEvent {
    fn without_services(&self) -> bool {
        matches!(
            self,
            Self::Quit
                | Self::About
                | Self::Action(TrayAction::Open | TrayAction::Hide | TrayAction::Quit)
        )
    }
}

#[derive(Default)]
struct Waiting(VecDeque<NativeEvent>);

impl Waiting {
    const LIMIT: usize = 64;

    fn take(
        &mut self,
        incoming: impl IntoIterator<Item = NativeEvent>,
        ready: bool,
    ) -> (Vec<NativeEvent>, Vec<NativeEvent>) {
        let mut now: Vec<_> = if ready {
            self.0.drain(..).collect()
        } else {
            Vec::new()
        };
        let mut refused = Vec::new();
        for event in incoming {
            if ready || event.without_services() {
                now.push(event);
            } else if self.0.len() < Self::LIMIT {
                self.0.push_back(event);
            } else {
                refused.push(event);
            }
        }
        (now, refused)
    }
}

const QUEUE: usize = 64;

impl Default for NativeEvents {
    fn default() -> Self {
        let (sender, receiver) = mpsc::sync_channel(QUEUE);
        let (quits, quit_requests) = futures::channel::mpsc::unbounded();
        Self {
            sender,
            receiver: Arc::new(Mutex::new(receiver)),
            links: NativeDeepLinks::default(),
            quits,
            quit_requests: Arc::new(Mutex::new(Some(quit_requests))),
        }
    }
}

impl NativeEvents {
    pub fn open_urls(&self, urls: Vec<String>) -> bool {
        if urls.len() > QUEUE {
            tracing::warn!(count = urls.len(), "Too many deep links at once");
            return false;
        }
        let mut taken = true;
        for url in urls {
            match self.links.receive(&url) {
                Ok(id) => {
                    if self
                        .sender
                        .try_send(NativeEvent::DeepLink { id, raw: url })
                        .is_err()
                    {
                        let _ = self.links.acknowledge(id);
                        tracing::warn!("Native event queue is full");
                        taken = false;
                    }
                }
                Err(error) => {
                    tracing::warn!("Deep link rejected: {error}");
                    taken = false;
                }
            }
        }
        taken
    }

    pub fn relaunched(&self, urls: Vec<String>) -> bool {
        let shown = self
            .sender
            .try_send(NativeEvent::Action(TrayAction::Open))
            .is_ok();
        if !shown {
            tracing::warn!("Native event queue is full");
        }
        if urls.is_empty() {
            shown
        } else {
            self.open_urls(urls)
        }
    }

    pub fn has_links(&self) -> bool {
        [false, true].into_iter().any(|shares| {
            self.links
                .pending(shares)
                .is_ok_and(|links| !links.is_empty())
        })
    }

    pub fn install(&self, application: &Application) {
        let links = self.clone();
        application.on_open_urls(move |urls| {
            links.open_urls(urls);
        });
        let reopen = self.clone();
        application.on_reopen(move |_| reopen.send(NativeEvent::Action(TrayAction::Open)));
    }

    pub fn next(&self) -> Option<NativeEvent> {
        self.receiver.lock().ok()?.try_recv().ok()
    }

    fn send(&self, event: NativeEvent) {
        if self.sender.try_send(event).is_err() {
            tracing::warn!("Native event queue is full");
        }
    }

    fn quit(&self) {
        let _ = self.quits.unbounded_send(());
    }

    fn route_tray_quits(&self) {
        let quits = self.quits.clone();
        crate::platform::tray::on_quit(move || {
            let _ = quits.unbounded_send(());
        });
    }

    #[cfg(test)]
    fn take_quits(&self) -> usize {
        let mut requests = self.quit_requests.lock().unwrap();
        let Some(requests) = requests.as_mut() else {
            return 0;
        };
        std::iter::from_fn(|| requests.try_recv().ok()).count()
    }

    pub fn route_quits(&self, cx: &mut App, mut quit: impl FnMut(&mut App) + 'static) {
        let Some(mut requests) = self.quit_requests.lock().ok().and_then(|mut r| r.take()) else {
            return;
        };
        cx.spawn(async move |cx| {
            while requests.next().await.is_some() {
                cx.update(&mut quit);
            }
        })
        .detach();
    }

    pub fn attach(&self, cx: &mut App) -> (NativeHandles, Vec<String>) {
        let mut errors = Vec::new();
        self.route_tray_quits();
        let tray = match NativeTray::new() {
            Ok(tray) => Some(tray),
            Err(error) => {
                errors.push(format!("Tray: {error}"));
                None
            }
        };
        let sender = self.sender.clone();
        let shortcuts: Result<NativeShortcuts> = NativeShortcuts::new(move |id, pressed| {
            if pressed && id.as_ref() == crate::recording_shortcut::RECORD_SHORTCUT_ID {
                let _ = sender.try_send(NativeEvent::Action(TrayAction::StartMeeting));
            }
        });
        let shortcuts = match shortcuts {
            Ok(shortcuts) => {
                let hub = Rc::new(RefCell::new(ShortcutHub::new(shortcuts)));
                cx.set_global(RecordingHotkeys { hub: hub.clone() });
                Some(hub)
            }
            Err(error) => {
                errors.push(format!("Global shortcuts: {error}"));
                None
            }
        };
        self.install_menu_actions(cx);
        let locale = crate::i18n::current_locale(cx);
        let initial_menus = MenuState {
            fullscreen: false,
            locale,
        };
        cx.set_menus(app_menus(&initial_menus));
        let menus = Rc::new(RefCell::new(Some(initial_menus)));
        let locale_subscription = cx.observe_global::<crate::i18n::LocaleState>({
            let menus = menus.clone();
            move |cx| {
                let locale = crate::i18n::current_locale(cx);
                let mut current = menus.borrow_mut();
                if let Some(state) = current.as_mut()
                    && state.locale != locale
                {
                    state.locale = locale;
                    cx.set_menus(app_menus(state));
                }
            }
        });
        (
            NativeHandles {
                tray,
                _shortcuts: shortcuts,
                menus,
                _locale_subscription: Some(locale_subscription),
                waiting: Waiting::default(),
            },
            errors,
        )
    }

    pub(crate) fn install_menu_actions(&self, cx: &mut App) {
        let events = self.clone();
        cx.on_action(move |_: &About, _| events.send(NativeEvent::About));
        let events = self.clone();
        cx.on_action(move |_: &Settings, _| events.send(NativeEvent::Action(TrayAction::Settings)));
        let events = self.clone();
        cx.on_action(move |_: &Quit, cx| {
            if crate::application::is_quit_drain_closing(cx) {
                return;
            }
            let _ = cx;
            events.quit();
        });
        let events = self.clone();
        cx.on_action(move |_: &NewNote, _| events.send(NativeEvent::NewNote));
        cx.on_action(|_: &HideApp, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
        cx.on_action(|_: &ActualSize, cx| zoom::apply(zoom::Step::Reset, cx));
        cx.on_action(|_: &ZoomIn, cx| zoom::apply(zoom::Step::In, cx));
        cx.on_action(|_: &ZoomOut, cx| zoom::apply(zoom::Step::Out, cx));
        cx.on_action(|_: &ToggleFullScreen, cx| {
            on_active_window(cx, |window, _| window.toggle_fullscreen())
        });
        cx.on_action(|_: &Minimize, cx| on_active_window(cx, |window, _| window.minimize_window()));
        cx.on_action(|_: &Zoom, cx| on_active_window(cx, |window, _| window.zoom_window()));
        cx.on_action(|_: &Undo, cx| replay(cx, "cmd-z"));
        cx.on_action(|_: &Redo, cx| replay(cx, "cmd-shift-z"));
        cx.on_action(|_: &Cut, cx| replay(cx, "cmd-x"));
        cx.on_action(|_: &Copy, cx| replay(cx, "cmd-c"));
        cx.on_action(|_: &Paste, cx| replay(cx, "cmd-v"));
        cx.on_action(|_: &SelectAll, cx| replay(cx, "cmd-a"));
        cx.on_action(|_: &ReportBug, cx| cx.open_url(FEEDBACK_URL));
        cx.on_action(|_: &SuggestFeature, cx| cx.open_url(FEEDBACK_URL));
        cx.bind_keys(menu_bindings());
        cx.bind_keys(workspace_bindings(cx));
        cx.bind_keys(quit_bindings());
        cx.bind_keys(zoom_bindings());
    }

    pub fn sync_menus(&self, handles: &mut NativeHandles, state: MenuState, cx: &mut App) {
        let mut current = handles.menus.borrow_mut();
        if current.as_ref() != Some(&state) {
            cx.set_menus(app_menus(&state));
            *current = Some(state);
        }
    }

    pub fn poll(
        &self,
        handles: &mut NativeHandles,
        model: &TrayModel,
        main: WindowHandle<ApplicationView>,
        cx: &mut App,
    ) {
        let ready = main
            .update(cx, |view, _, _| view.native_ready())
            .unwrap_or(false);
        let mut incoming = Vec::new();
        if let Some(tray) = &mut handles.tray {
            if ready && let Err(error) = tray.update(model) {
                tracing::warn!(%error, "tray update failed");
            }
            incoming.extend(tray.poll().into_iter().map(NativeEvent::Action));
        }
        for _ in 0..64 {
            let Some(event) = self.next() else {
                break;
            };
            incoming.push(event);
        }
        let (events, refused) = handles.waiting.take(incoming, ready);
        for event in refused {
            tracing::warn!("Native event dropped while services start");
            if let NativeEvent::DeepLink { id, .. } = event {
                let _ = self.links.acknowledge(id);
            }
        }
        for event in events {
            let id = match &event {
                NativeEvent::DeepLink { id, .. } => Some(*id),
                _ => None,
            };
            let _ = main.update(cx, |view, window, cx| view.native_event(event, window, cx));
            if let Some(id) = id {
                let _ = self.links.acknowledge(id);
            }
        }
    }
}

pub fn answer_quit_events(quitting: bool) {
    let _ = quitting;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quitting_works_before_services_start_and_other_events_wait_in_order() {
        let mut waiting = Waiting::default();
        let (now, refused) = waiting.take(
            [
                NativeEvent::NewNote,
                NativeEvent::Action(TrayAction::Open),
                NativeEvent::Action(TrayAction::Settings),
                NativeEvent::Action(TrayAction::Quit),
                NativeEvent::Quit,
            ],
            false,
        );
        assert!(refused.is_empty());
        assert!(matches!(
            now.as_slice(),
            [
                NativeEvent::Action(TrayAction::Open),
                NativeEvent::Action(TrayAction::Quit),
                NativeEvent::Quit,
            ]
        ));
        let (now, _) = waiting.take([NativeEvent::About], true);
        assert!(matches!(
            now.as_slice(),
            [
                NativeEvent::NewNote,
                NativeEvent::Action(TrayAction::Settings),
                NativeEvent::About
            ]
        ));
    }

    #[gpui::test]
    fn single_press_quit_shortcut_and_app_menu_quit_immediately(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        struct TestView;
        impl gpui::Render for TestView {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                gpui::Empty
            }
        }

        let events = NativeEvents::default();
        cx.update(|cx| events.install_menu_actions(cx));
        let window: gpui::AnyWindowHandle = cx.add_window(|_, _| TestView).into();
        let menus = app_menus(&MenuState {
            fullscreen: false,
            locale: crate::i18n::SOURCE_LOCALE,
        });
        let quit_action = menus
            .iter()
            .flat_map(|menu| &menu.items)
            .find_map(|item| match item {
                MenuItem::Action { action, .. } if action.as_any().is::<Quit>() => {
                    Some(action.boxed_clone())
                }
                _ => None,
            })
            .expect("app menu must include Quit action");
        cx.update(|cx| cx.dispatch_action(quit_action.as_ref()));
        assert_eq!(events.take_quits(), 1);
        assert!(events.next().is_none());

        {
            let handled = cx
                .update(|cx| {
                    cx.update_window(window, |_, window, cx| {
                        window.draw(cx).clear(cx);
                        window.dispatch_keystroke(Keystroke::parse("ctrl-q").unwrap(), cx)
                    })
                })
                .unwrap();
            assert!(handled, "quit shortcut must be handled on the first press");
            assert_eq!(events.take_quits(), 1);
            assert!(events.next().is_none());
        }
    }

    #[gpui::test]
    fn every_quit_entry_point_reaches_the_one_quit_path_without_waiting_for_a_tick(
        cx: &mut gpui::TestAppContext,
    ) {
        let events = NativeEvents::default();
        let quits = Rc::new(std::cell::Cell::new(0));
        cx.update(|cx| {
            events.install_menu_actions(cx);
            let quits = quits.clone();
            events.route_quits(cx, move |_| quits.set(quits.get() + 1));
        });
        let mut expected = 0;
        let mut reaches = |name: &str, cx: &mut gpui::TestAppContext| {
            cx.run_until_parked();
            expected += 1;
            assert_eq!(quits.get(), expected, "{name} must reach the quit path");
        };

        cx.update(|cx| cx.dispatch_action(&Quit));
        reaches("the Quit action", cx);

        events.route_tray_quits();
        crate::platform::tray::menu_event(tray_icon::menu::MenuEvent {
            id: tray_icon::menu::MenuId::new("grail_tray_quit"),
        });
        reaches("the tray menu's Quit click", cx);

        assert!(
            events.next().is_none(),
            "no quit goes through the polled queue"
        );
    }

    #[test]
    fn a_launch_link_is_reported_until_it_opens() {
        let events = NativeEvents::default();
        assert!(!events.has_links());
        assert!(events.open_urls(vec!["grail://auth/callback?code=1".into()]));
        assert!(events.has_links());
        let Some(NativeEvent::DeepLink { id, .. }) = events.next() else {
            panic!("the link is queued");
        };
        assert!(events.has_links(), "a queued link hasn't opened yet");
        events.links.acknowledge(id).unwrap();
        assert!(!events.has_links());
    }

    #[test]
    fn a_relaunch_fails_when_the_running_app_cant_take_it() {
        let events = NativeEvents::default();
        let links = |count: usize| {
            (0..count)
                .map(|n| format!("grail-staging://auth/callback?code={n}"))
                .collect::<Vec<_>>()
        };
        assert!(!events.open_urls(links(QUEUE + 1)));
        assert!(
            events.next().is_none(),
            "a batch is taken whole or not at all"
        );

        for _ in 0..QUEUE {
            events.sender.try_send(NativeEvent::NewNote).unwrap();
        }
        assert!(!events.relaunched(Vec::new()));
    }

    #[test]
    fn app_menus_builds_localized_structure_and_tracks_locale_in_state() {
        let en = MenuState {
            fullscreen: false,
            locale: "en",
        };
        let ko = MenuState {
            fullscreen: false,
            locale: "ko",
        };
        let ja = MenuState {
            fullscreen: false,
            locale: "ja",
        };
        assert_ne!(en, ko, "locale changes must trigger a menu rebuild");
        let en_menus = app_menus(&en);
        let ko_menus = app_menus(&ko);
        let ja_menus = app_menus(&ja);
        assert_eq!(en_menus.len(), 6);
        assert_eq!(ko_menus.len(), 6);
        assert_eq!(en_menus[0].name, "Grail");
        assert_eq!(ko_menus[0].name, "Grail");
        assert_eq!(en_menus[1].name, "File");
        assert_eq!(ko_menus[1].name, "파일");
        assert_eq!(ko_menus[2].name, "편집");
        assert_eq!(ko_menus[3].name, "보기");
        assert_eq!(ko_menus[4].name, "윈도우");
        assert_eq!(ko_menus[5].name, "도움말");
        assert_ne!(ko_menus[1].name, en_menus[1].name);
        assert_eq!(ja_menus[1].name, "ファイル");

        fn action_names(menu: &Menu) -> Vec<&str> {
            menu.items
                .iter()
                .filter_map(|item| match item {
                    MenuItem::Action { name, .. } => Some(name.as_ref()),
                    _ => None,
                })
                .collect()
        }
        assert_eq!(
            action_names(&ko_menus[0]),
            vec![
                "Grail에 관하여",
                "설정",
                "Grail 가리기",
                "기타 가리기",
                "모두 보기",
                "종료",
            ]
        );
    }
}
