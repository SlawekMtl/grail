use std::{fs, sync::Arc};

use desktop_runtime::{CancellationToken, Profile, RuntimeHandle, ServiceError};
use serde_json::json;

use super::{data, storage::PreparedMove};

async fn runtime(root: &std::path::Path) -> RuntimeHandle {
    let (runtime, ready) = RuntimeHandle::start(Profile {
        database: root.join("library.sqlite"),
    })
    .unwrap();
    ready.receive().await.unwrap();
    runtime
}

#[tokio::test]
async fn channel_onboarding_follows_shipping_store_json() {
    use crate::product::onboarding;
    use grail_desktop_identity::store_json::StoreJson;
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path()).await;
    let needed = || async {
        onboarding::needed(
            data::setting_value(&runtime, onboarding::NEEDED_KEY.into())
                .await
                .unwrap()
                .as_ref(),
        )
    };
    let fresh = Arc::new(StoreJson::at(root.path().join("fresh/store.json")));
    onboarding::import_shipping(&runtime, fresh.clone())
        .await
        .unwrap();
    assert!(needed().await, "no shipping onboarding yet");

    let shipping = Arc::new(StoreJson::at(root.path().join("store.json")));
    shipping
        .set("desktop", "OnboardingNeeded2", json!(false))
        .unwrap();
    onboarding::import_shipping(&runtime, shipping)
        .await
        .unwrap();
    assert!(!needed().await);

    onboarding::complete(&runtime, Some(fresh.clone()))
        .await
        .unwrap();
    assert_eq!(
        fresh.get("desktop", "OnboardingNeeded2").unwrap(),
        Some(json!(false))
    );
}

#[tokio::test]
async fn onboarding_is_durable_and_reuses_the_welcome_session() {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path()).await;
    let first = data::complete_onboarding(&runtime).await.unwrap();
    let second = data::complete_onboarding(&runtime).await.unwrap();
    assert_eq!(first, second);
    let session = first.0.to_string();
    let documents = runtime
        .read(CancellationToken::new(), move |services| async move {
            services
                .executor
                .execute(
                    "SELECT body FROM session_documents WHERE session_id = ?".into(),
                    vec![json!(session)],
                )
                .await
                .map_err(|error| ServiceError::Failed(error.to_string().into()))
        })
        .unwrap()
        .receive()
        .await
        .unwrap();
    let body = documents[0]["body"].as_str().unwrap();
    assert!(body.contains("Join &amp; record") || body.contains("Join & record"));
    assert_eq!(
        data::setting_value(&runtime, "onboarding_needed".into())
            .await
            .unwrap(),
        Some(json!(false))
    );
    runtime.shutdown().await.unwrap();
    let reopened = self::runtime(root.path()).await;
    assert_eq!(data::complete_onboarding(&reopened).await.unwrap(), first);
    reopened.shutdown().await.unwrap();
}

#[test]
fn storage_move_checks_containment_tampering_and_rolls_back_pointer() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let target = root.path().join("target");
    fs::create_dir_all(source.join("empty")).unwrap();
    fs::write(source.join("database"), b"sqlite fixture").unwrap();
    let cancel = CancellationToken::new();
    assert!(PreparedMove::prepare(&source, &source.join("child"), &cancel).is_err());
    let prepared = PreparedMove::prepare(&source, &target, &cancel).unwrap();
    fs::write(source.join("database"), b"changed after prepare").unwrap();
    assert!(matches!(
        prepared.commit(&root.path().join("pointer.json"), &cancel),
        Err(ServiceError::Conflict)
    ));
    prepared.abort().unwrap();
    let prepared = PreparedMove::prepare(&source, &target, &cancel).unwrap();
    let pointer = root.path().join("pointer.json");
    fs::write(&pointer, "\"old\"").unwrap();
    let committed = prepared.commit(&pointer, &cancel).unwrap();
    assert_eq!(
        fs::read(target.join("database")).unwrap(),
        b"changed after prepare"
    );
    assert!(source.join("database").exists());
    assert!(target.join("empty").is_dir());
    committed.rollback().unwrap();
    assert_eq!(fs::read_to_string(&pointer).unwrap(), "\"old\"");
    assert!(PreparedMove::prepare(&source, &target, &cancel).is_err());
    cancel.cancel();
    assert!(matches!(
        PreparedMove::prepare(&source, &root.path().join("cancelled"), &cancel),
        Err(ServiceError::Cancelled)
    ));
}
