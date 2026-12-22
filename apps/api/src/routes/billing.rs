use super::subscription_aliases;
use crate::{
    auth::{self, AuthState},
    env::RuntimeConfig,
};
use axum::{Router, middleware};
use std::sync::Arc;

pub(crate) fn router(
    env: &RuntimeConfig,
    analytics: Arc<grail_analytics::AnalyticsClient>,
) -> Router {
    let Some((stripe, loops)) = env.subscription.as_ref() else {
        return Router::new();
    };
    let config = grail_api_subscription::SubscriptionConfig::new(&env.supabase, stripe, loops)
        .with_analytics(analytics);
    let router = subscription_aliases(grail_api_subscription::billing_router(config))
        .route_layer(middleware::from_fn(auth::sentry_and_analytics))
        .route_layer(middleware::from_fn_with_state(
            AuthState::new(&env.supabase.supabase_url),
            auth::require_auth,
        ));
    if env.grail_billing_webhooks {
        router.merge(crate::billing_webhook::router())
    } else if env.upstreams.grail_billing_origin.is_some() {
        router.route(
            "/webhook/stripe",
            axum::routing::post(|| async { axum::http::StatusCode::NOT_FOUND }),
        )
    } else {
        router
    }
}
