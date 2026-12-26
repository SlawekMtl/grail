use std::{
    ffi::OsStr,
    future::Future,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

static HEADLESS: AtomicBool = AtomicBool::new(false);

pub fn go_headless() {
    HEADLESS.store(true, Ordering::Relaxed);
}

pub fn headless() -> bool {
    HEADLESS.load(Ordering::Relaxed)
}

pub fn screen_unlocked() -> bool {
    use windows::Win32::{Foundation::HANDLE, System::StationsAndDesktops::*};

    unsafe {
        let Ok(desktop) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS)
        else {
            return false;
        };
        let mut name = [0u16; 64];
        let read = GetUserObjectInformationW(
            HANDLE(desktop.0),
            UOI_NAME,
            Some(name.as_mut_ptr().cast()),
            std::mem::size_of_val(&name) as u32,
            None,
        );
        crate::log_err!(CloseDesktop(desktop));
        read.is_ok()
            && String::from_utf16_lossy(&name)
                .trim_end_matches('\0')
                .eq_ignore_ascii_case("Default")
    }
}

pub fn open(target: impl AsRef<OsStr>) -> std::io::Result<()> {
    if headless() {
        return Ok(());
    }
    open::that(target)
}

pub fn dialog<T, F: Future<Output = Option<T>>>(
    show: impl FnOnce() -> F,
) -> impl Future<Output = Option<T>> {
    let shown = (!headless()).then(show);
    async move {
        match shown {
            Some(shown) => shown.await,
            None => None,
        }
    }
}

pub fn resolve_dialog_directory(directory: &Path) -> Option<PathBuf> {
    if !directory.as_os_str().is_empty() {
        if directory.is_dir() {
            return Some(directory.to_path_buf());
        }
        if let Some(parent) = directory.parent().filter(|parent| parent.is_dir()) {
            return Some(parent.to_path_buf());
        }
    }
    dirs::download_dir()
        .filter(|path| path.is_dir())
        .or_else(|| dirs::home_dir().filter(|path| path.is_dir()))
}

pub struct DialogParentGuard(Option<u64>);

impl DialogParentGuard {
    pub fn focus(&self) {
        if let Some(id) = self.0 {
            dialog_parents::focus(id);
        }
    }
}

impl Drop for DialogParentGuard {
    fn drop(&mut self) {
        if let Some(id) = self.0.take() {
            dialog_parents::unregister(id);
        }
    }
}

pub fn register_dialog_parent(
    handle: Option<raw_window_handle::RawWindowHandle>,
) -> DialogParentGuard {
    DialogParentGuard(dialog_parents::register(handle))
}

pub fn file_dialog() -> rfd::AsyncFileDialog {
    let dialog = rfd::AsyncFileDialog::new();
    let dialog = match dialog_parents::current() {
        Some(parent) => dialog.set_parent(&parent),
        None => dialog,
    };
    dialog
}

pub fn message_dialog() -> rfd::AsyncMessageDialog {
    let dialog = rfd::AsyncMessageDialog::new();
    let dialog = match dialog_parents::current() {
        Some(parent) => dialog.set_parent(&parent),
        None => dialog,
    };
    dialog
}

pub fn message_dialogs_available() -> bool {
    true
}

mod dialog_parents {
    use std::sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    };

    use raw_window_handle::{
        DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
        WindowHandle,
    };

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Token {
        Win32(std::num::NonZeroIsize),
    }

    #[derive(Default)]
    pub(super) struct Registry {
        windows: Vec<(u64, Token)>,
        active: Option<u64>,
    }

    impl Registry {
        pub(super) fn push(&mut self, id: u64, token: Token) {
            self.windows.push((id, token));
        }

        pub(super) fn focus(&mut self, id: u64) {
            if self.windows.iter().any(|(existing, _)| *existing == id) {
                self.active = Some(id);
            }
        }

        pub(super) fn remove(&mut self, id: u64) {
            self.windows.retain(|(existing, _)| *existing != id);
            if self.active == Some(id) {
                self.active = None;
            }
        }

        pub(super) fn active_token(&self) -> Option<Token> {
            self.active
                .and_then(|id| {
                    self.windows
                        .iter()
                        .find_map(|(existing, token)| (*existing == id).then_some(*token))
                })
                .or_else(|| self.windows.last().map(|(_, token)| *token))
        }
    }

    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    static REGISTRY: Mutex<Registry> = Mutex::new(Registry {
        windows: Vec::new(),
        active: None,
    });

    pub(super) fn register(handle: Option<RawWindowHandle>) -> Option<u64> {
        let token = match handle {
            Some(RawWindowHandle::Win32(handle)) => Token::Win32(handle.hwnd),
            _ => return None,
        };
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        REGISTRY
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(id, token);
        Some(id)
    }

    pub(super) fn focus(id: u64) {
        REGISTRY
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .focus(id);
    }

    pub(super) fn unregister(id: u64) {
        REGISTRY
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(id);
    }

    pub(super) struct NativeParent(Token);

    fn is_live(token: Token) -> bool {
        match token {
            Token::Win32(hwnd) => unsafe {
                windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(
                    windows::Win32::Foundation::HWND(hwnd.get() as *mut _),
                ))
            }
            .as_bool(),
        }
    }

    pub(super) fn current() -> Option<NativeParent> {
        let token = REGISTRY
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .active_token()?;
        if !is_live(token) {
            return None;
        }
        Some(NativeParent(token))
    }

    impl HasWindowHandle for NativeParent {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let raw = match self.0 {
                Token::Win32(hwnd) => {
                    RawWindowHandle::Win32(raw_window_handle::Win32WindowHandle::new(hwnd))
                }
            };
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }

    impl HasDisplayHandle for NativeParent {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::windows())
        }
    }

    #[cfg(test)]
    mod tests {
        use std::num::NonZeroIsize;

        use super::*;

        #[test]
        fn dialog_parent_registry_preserves_active_window_when_auxiliary_windows_register() {
            let mut registry = Registry::default();
            let main = Token::Win32(NonZeroIsize::new(101).unwrap());
            let auxiliary = Token::Win32(NonZeroIsize::new(202).unwrap());
            let note = Token::Win32(NonZeroIsize::new(303).unwrap());

            registry.push(1, main);
            assert_eq!(registry.active_token(), Some(main));

            registry.focus(1);
            registry.push(2, auxiliary);
            assert_eq!(registry.active_token(), Some(main));

            registry.push(3, note);
            assert_eq!(registry.active_token(), Some(main));
            registry.focus(3);
            assert_eq!(registry.active_token(), Some(note));
            registry.remove(3);
            assert_eq!(registry.active_token(), Some(auxiliary));
            registry.focus(1);
            assert_eq!(registry.active_token(), Some(main));
            registry.remove(1);
            assert_eq!(registry.active_token(), Some(auxiliary));
            registry.remove(2);
            assert_eq!(registry.active_token(), None);
        }
    }
}
