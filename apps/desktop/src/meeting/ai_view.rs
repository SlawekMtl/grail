use std::sync::Arc;

use gpui::Global;

use super::ai::AiServices;

#[derive(Clone)]
pub struct AiViewServices {
    pub ai: Arc<AiServices>,
}
impl Global for AiViewServices {}
