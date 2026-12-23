use std::rc::Rc;

use desktop_runtime::{Result, ServiceError};
use gpui::{App, Global, Window};

pub trait WindowLevel {
    fn always_on_top(&self, window: &Window) -> Result<bool>;
    fn set_always_on_top(&self, window: &Window, on: bool) -> Result<()>;
}

#[derive(Clone)]
pub struct WindowLevels(pub Rc<dyn WindowLevel>);

impl Global for WindowLevels {}

pub fn window_level(cx: &App) -> Rc<dyn WindowLevel> {
    cx.try_global::<WindowLevels>()
        .map(|levels| levels.0.clone())
        .unwrap_or_else(|| Rc::new(Native))
}

struct Native;

impl WindowLevel for Native {
    fn always_on_top(&self, _: &Window) -> Result<bool> {
        Err(ServiceError::Unsupported(
            "Always on Top is not available on this platform yet".into(),
        ))
    }

    fn set_always_on_top(&self, _: &Window, _: bool) -> Result<()> {
        Err(ServiceError::Unsupported(
            "Always on Top is not available on this platform yet".into(),
        ))
    }
}
