mod auth;
mod error;
mod mcp;
mod oauth;
mod routes;
mod state;

pub use auth::require_cloud_connector_auth;
pub use error::CloudApiError;
pub use oauth::metadata_router as oauth_metadata_router;
pub use routes::{connector_router, management_router};
pub use state::{AppState, CloudApiConfig};

pub fn openapi() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;

    #[derive(OpenApi)]
    #[openapi(
        paths(
            routes::get_settings,
            routes::update_settings,
            routes::list_keys,
            routes::create_key,
            routes::revoke_key,
            routes::publish_snapshot,
            routes::delete_snapshot,
            routes::list_meetings,
            routes::get_meeting,
            routes::get_transcript,
            routes::get_history,
            routes::export_meeting,
        ),
        components(schemas(
            routes::CloudApiSettings,
            routes::UpdateSettingsBody,
            routes::ApiKeyInfo,
            routes::CreatedApiKey,
            routes::CreateApiKeyBody,
            routes::SnapshotReceipt,
            error::ErrorEnvelope,
            grail_agent_access::MeetingListItem,
            grail_agent_access::MeetingPage,
            grail_agent_access::Pagination,
            grail_agent_access::TranscriptPage,
            grail_agent_access::Document,
            grail_agent_access::Participant,
            grail_agent_access::ActionItem,
            grail_agent_access::Meeting,
            grail_agent_access::Transcript,
            grail_agent_access::MeetingExport,
        )),
        tags(
            (name = "cloud-api", description = "Opt-in hosted access to Grail meeting data")
        )
    )]
    struct CloudApiDoc;

    CloudApiDoc::openapi()
}
