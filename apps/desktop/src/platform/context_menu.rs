use futures::channel::oneshot;
use gpui::{App, Pixels, Point, SharedString, Window};

#[derive(Clone)]
pub struct MenuItem {
    pub label: SharedString,
    pub icon: Option<&'static str>,
    pub disabled: bool,
    pub destructive: bool,
    pub separator: bool,
}

impl MenuItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            disabled: false,
            destructive: false,
            separator: false,
        }
    }

    pub fn icon(mut self, path: &'static str) -> Self {
        self.icon = Some(path);
        self
    }

    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    pub fn after_separator(mut self) -> Self {
        self.separator = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

pub fn show(
    window: &Window,
    position: Point<Pixels>,
    items: &[MenuItem],
    cx: &App,
) -> Option<oneshot::Receiver<Option<usize>>> {
    return {
        let _ = cx;
        win32::show(window, position, items)
    };
}

mod win32;
