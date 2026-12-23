use std::sync::Arc;

use super::{
    ai::{ProviderAdapter, ProviderResolver},
    config::{NO_PROVIDER, ProviderServices, preferences},
    model::failure,
};

impl ProviderServices {
    pub fn ai_resolver(&self) -> ProviderResolver {
        let services = self.clone();
        Arc::new(move |_| {
            let services = services.clone();
            Box::pin(async move {
                let settings = preferences(&services.runtime).await?;
                let model = settings.text("current_llm_model");
                if settings.text("current_llm_provider") != super::claude_code::PROVIDER
                    || model.is_empty()
                {
                    return Err(failure(NO_PROVIDER));
                }
                Ok(Arc::new(super::claude_code::resolve(model)?) as Arc<dyn ProviderAdapter>)
            })
        })
    }
}
