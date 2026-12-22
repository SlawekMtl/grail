use axum::{extract::Request, middleware::Next, response::Response};

use grail_api_auth::AuthContext;
pub use grail_api_auth::{AuthState, require_auth};

pub async fn sentry_and_analytics(mut request: Request, next: Next) -> Response {
    if let Some(auth) = request.extensions().get::<AuthContext>() {
        let user_id = auth.claims.sub.clone();
        if sentry::types::Uuid::parse_str(&user_id).is_ok() {
            let account = user_id.clone();
            sentry::configure_scope(|scope| {
                scope.add_event_processor(move |mut event| {
                    event.user = Some(sentry::User {
                        id: Some(account.clone()),
                        ..Default::default()
                    });
                    Some(event)
                });
            });
        }
        request
            .extensions_mut()
            .insert(grail_analytics::AuthenticatedUserId(user_id));
    }

    if request
        .headers()
        .get(grail_analytics::USAGE_DATA_HEADER)
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"off"))
    {
        request
            .extensions_mut()
            .insert(grail_analytics::AnalyticsOptOut);
    }

    next.run(request).await
}
