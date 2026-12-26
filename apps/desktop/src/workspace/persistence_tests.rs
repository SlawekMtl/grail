use std::sync::Arc;

use desktop_runtime::{CancellationToken, Profile, RuntimeHandle, ServiceError, SessionId};
use futures::executor::block_on;
use serde_json::{Value, json};

use super::{
    navigation::Route,
    notes,
    picker::{self, NOTES_QUERY, load_recent, save_recent},
    pins, search,
    shell::StartupNoteList,
    templates, undo_delete,
};
use crate::product::settings;

#[test]
fn channel_pins_and_recent_notes_live_in_shipping_store_json() {
    use grail_desktop_identity::store_json::StoreJson;
    block_on(async {
        let (directory, runtime) = start().await;
        let store = Arc::new(StoreJson::at(directory.path().join("store.json")));
        let shipping_pins = json!([
            {"type": "sessions", "id": "note", "state": {"view": null}, "pinned": true},
            {"type": "settings", "state": {"tab": "calendar"}, "pinned": true},
        ]);
        store
            .set("desktop", "PinnedTabs", json!(shipping_pins.to_string()))
            .unwrap();
        store
            .set("desktop", "RecentlyOpenedSessions", json!(r#"["b","a"]"#))
            .unwrap();

        let (base, routes) = pins::load(&runtime, Some(store.clone()))
            .unwrap()
            .receive()
            .await
            .unwrap();
        assert_eq!(
            routes,
            vec![
                Route::Session(SessionId("note".into())),
                Route::settings("calendar")
            ]
        );
        let pinned: Arc<[Route]> = vec![Route::Templates].into();
        pins::save(&runtime, Some(store.clone()), base.clone(), pinned)
            .unwrap()
            .receive()
            .await
            .unwrap();
        let written: Value = serde_json::from_str(
            store
                .get("desktop", "PinnedTabs")
                .unwrap()
                .unwrap()
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(written, json!([{"type": "templates", "pinned": true}]));
        assert!(matches!(
            pins::save(&runtime, Some(store.clone()), base, Arc::from([]))
                .unwrap()
                .receive()
                .await,
            Err(ServiceError::Conflict)
        ));

        let recent = load_recent(&runtime, Some(store.clone()), CancellationToken::new())
            .unwrap()
            .receive()
            .await
            .unwrap();
        assert_eq!(recent, vec![SessionId("b".into()), SessionId("a".into())]);
        save_recent(&runtime, Some(store.clone()), vec![SessionId("c".into())])
            .unwrap()
            .receive()
            .await
            .unwrap();
        assert_eq!(
            store.get("desktop", "RecentlyOpenedSessions").unwrap(),
            Some(json!(r#"["c"]"#))
        );
        runtime.shutdown().await.unwrap();
    });
}

#[test]
fn pins_use_cas_and_malformed_storage_cannot_become_empty_success() {
    block_on(async {
        let (_directory, runtime) = start().await;
        let (base, routes) = pins::load(&runtime, None).unwrap().receive().await.unwrap();
        assert!(routes.is_empty());
        let routes: Arc<[Route]> = vec![Route::Templates, Route::settings("app")].into();
        pins::save(&runtime, None, base.clone(), routes.clone())
            .unwrap()
            .receive()
            .await
            .unwrap();
        assert!(matches!(
            pins::save(&runtime, None, base, Arc::from([]))
                .unwrap()
                .receive()
                .await,
            Err(ServiceError::Conflict)
        ));
        let (_, restored) = pins::load(&runtime, None).unwrap().receive().await.unwrap();
        assert_eq!(restored.as_slice(), routes.as_ref());
        execute(
            &runtime,
            "UPDATE app_settings SET value_json = '{broken' WHERE id = 'gpui_pinned_tabs'",
            vec![],
        )
        .await;
        assert!(pins::load(&runtime, None).unwrap().receive().await.is_err());
        let raw = execute(
            &runtime,
            "SELECT value_json FROM app_settings WHERE id = 'gpui_pinned_tabs'",
            vec![],
        )
        .await;
        assert_eq!(raw[0]["value_json"], "{broken");
        runtime.shutdown().await.unwrap();
    });
}

#[test]
fn picker_finds_notes_by_their_participants_names_and_emails() {
    block_on(async {
        let (_directory, runtime) = start().await;
        execute(&runtime, "INSERT INTO sessions(id,title,created_at) VALUES ('call','Weekly sync','2024-01-03'),('guest','Planning','2024-01-02'),('left','Retro','2024-01-01')", vec![]).await;
        execute(&runtime, "INSERT INTO humans(id,name,email) VALUES ('dana','','danak.whitfield@example.com'),('omar','Omar Lindqvist','omar@example.com')", vec![]).await;
        execute(&runtime, "INSERT INTO session_participants(id,session_id,human_id,display_name,email,source,deleted_at) VALUES
            ('p1','call','dana','','','',NULL),
            ('p2','guest','','Mina Castell','mina.castell@example.net','auto',NULL),
            ('p3','left','omar','','','excluded',NULL),
            ('p4','left','','Sam Ortiz','','','deleted')", vec![]).await;
        let notes = execute(&runtime, NOTES_QUERY, vec![])
            .await
            .iter()
            .map(picker::note)
            .collect::<Vec<_>>();
        let titles = |query: &str| {
            search::rows(&notes, &[], query)
                .into_iter()
                .filter_map(|row| match row {
                    search::Row::Note { note, .. } => Some(note.title.to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(titles("dana"), ["Weekly sync"]);
        assert_eq!(titles("castell"), ["Planning"]);
        assert!(titles("omar").is_empty());
        assert!(titles("sam").is_empty());
        runtime.shutdown().await.unwrap();
    });
}

fn opening_runtime(directory: &tempfile::TempDir) -> (RuntimeHandle, std::fs::File) {
    let held =
        std::fs::File::create(directory.path().join("com.grail.staging.running.lock")).unwrap();
    held.try_lock().unwrap();
    let (runtime, _ready) = RuntimeHandle::start_with(
        Profile {
            database: directory.path().join("workspace.sqlite"),
        },
        desktop_runtime::Startup {
            lock_wait: std::time::Duration::from_secs(30),
            ..desktop_runtime::Startup::shipping(
                directory.path().to_path_buf(),
                "com.grail.staging",
            )
        },
    )
    .unwrap();
    (runtime, held)
}

#[test]
fn launch_note_list_waits_for_the_library_to_open() {
    let directory = tempfile::tempdir().unwrap();
    let (runtime, held) = opening_runtime(&directory);
    let list = StartupNoteList::request(&runtime);
    drop(held);
    block_on(async {
        list.0.await.unwrap().unwrap();
        runtime.shutdown().await.unwrap();
    });
}

#[test]
fn a_superseded_launch_note_list_is_cancelled() {
    let directory = tempfile::tempdir().unwrap();
    let (runtime, held) = opening_runtime(&directory);
    let list = StartupNoteList::request(&runtime);
    list.1.cancel();
    drop(held);
    block_on(async {
        assert!(matches!(
            list.0.await.unwrap(),
            Err(ServiceError::Cancelled)
        ));
        runtime.shutdown().await.unwrap();
    });
}

#[test]
fn launch_note_list_carries_the_row_settings() {
    block_on(async {
        let (_directory, runtime) = start().await;
        let current =
            settings::decode(&settings::read(&runtime).unwrap().receive().await.unwrap()).unwrap();
        for (key, value) in [
            ("use_24_hour_time", json!(true)),
            ("timezone", json!("Asia/Seoul")),
        ] {
            settings::save(&runtime, key.into(), current[key].clone(), value)
                .unwrap()
                .receive()
                .await
                .unwrap();
        }
        let list = StartupNoteList::request(&runtime);
        list.0.await.unwrap().unwrap();
        let timeline = list.2.await.unwrap();
        assert!(timeline.use_24_hour_time);
        assert_eq!(timeline.timezone, Some(chrono_tz::Asia::Seoul));
        runtime.shutdown().await.unwrap();
    });
}

#[test]
fn recently_opened_notes_persist_and_malformed_storage_reads_as_empty() {
    block_on(async {
        let (_directory, runtime) = start().await;
        let load = || async {
            load_recent(&runtime, None, CancellationToken::new())
                .unwrap()
                .receive()
                .await
                .unwrap()
        };
        assert!(load().await.is_empty());
        let recent = vec![SessionId("b".into()), SessionId("a".into())];
        save_recent(&runtime, None, recent.clone())
            .unwrap()
            .receive()
            .await
            .unwrap();
        assert_eq!(load().await, recent);
        execute(
            &runtime,
            "UPDATE app_settings SET value_json='{oops' WHERE id='gpui_recent_sessions'",
            vec![],
        )
        .await;
        assert!(load().await.is_empty());
        runtime.shutdown().await.unwrap();
    });
}

#[test]
fn note_picker_finds_each_note_body_through_its_session() {
    block_on(async {
        let (_directory, runtime) = start().await;
        let plan = execute(
            &runtime,
            &format!("EXPLAIN QUERY PLAN {NOTES_QUERY}"),
            vec![],
        )
        .await;
        assert!(!plan.is_empty());
        assert!(
            !plan.iter().any(|row| row["detail"]
                .as_str()
                .unwrap()
                .contains("idx_session_documents_kind")),
            "{plan:#?}"
        );
        runtime.shutdown().await.unwrap();
    });
}

async fn execute(runtime: &RuntimeHandle, sql: &str, params: Vec<Value>) -> Vec<Value> {
    let sql = sql.to_owned();
    runtime
        .submit(move |services| async move {
            services
                .executor
                .execute(sql, params)
                .await
                .map_err(|error| ServiceError::Failed(error.to_string().into()))
        })
        .unwrap()
        .receive()
        .await
        .unwrap()
}

async fn start() -> (tempfile::TempDir, RuntimeHandle) {
    let directory = tempfile::tempdir().unwrap();
    let (runtime, ready) = RuntimeHandle::start(Profile {
        database: directory.path().join("workspace.sqlite"),
    })
    .unwrap();
    ready.receive().await.unwrap();
    (directory, runtime)
}

#[test]
fn note_folder_resolution_follows_moved_and_locked_notes_and_rejects_deleted_notes() {
    block_on(async {
        let (directory, runtime) = start().await;
        let session = runtime
            .create_note("Folder reveal".into())
            .unwrap()
            .receive()
            .await
            .unwrap()
            .summary
            .id;
        let path = directory
            .path()
            .join("vault/sessions/Research")
            .join(session.0.as_ref());
        std::fs::create_dir_all(&path).unwrap();
        assert_eq!(
            notes::directory(&runtime, session.clone())
                .unwrap()
                .receive()
                .await
                .unwrap()
                .canonicalize()
                .unwrap(),
            path.canonicalize().unwrap()
        );
        execute(
            &runtime,
            "UPDATE sessions SET locked=1 WHERE id=?",
            vec![json!(session)],
        )
        .await;
        assert!(
            notes::directory(&runtime, session.clone())
                .unwrap()
                .receive()
                .await
                .is_ok()
        );
        execute(
            &runtime,
            "UPDATE sessions SET locked=0,deleted_at='deleted' WHERE id=?",
            vec![json!(session)],
        )
        .await;
        assert!(
            notes::directory(&runtime, session)
                .unwrap()
                .receive()
                .await
                .is_err()
        );
        assert!(path.is_dir());
        runtime.shutdown().await.unwrap();
    });
}

#[test]
fn note_folder_resolution_rejects_missing_directories_and_regular_files() {
    block_on(async {
        let (directory, runtime) = start().await;
        let session = runtime
            .create_note("Missing folder".into())
            .unwrap()
            .receive()
            .await
            .unwrap()
            .summary
            .id;
        let path = directory
            .path()
            .join("vault/sessions")
            .join(session.0.as_ref());
        let error = notes::directory(&runtime, session.clone())
            .unwrap()
            .receive()
            .await
            .unwrap_err();
        assert!(error.to_string().contains("Note folder is unavailable"));
        assert!(!path.exists());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not a directory").unwrap();
        let error = notes::directory(&runtime, session)
            .unwrap()
            .receive()
            .await
            .unwrap_err();
        assert!(error.to_string().contains("not a directory"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), "not a directory");
        runtime.shutdown().await.unwrap();
    });
}

#[test]
fn selecting_a_template_for_a_note_keeps_its_memo() {
    block_on(async {
        let (_directory, runtime) = start().await;
        let template = templates::create(&runtime)
            .unwrap()
            .receive()
            .await
            .unwrap();
        execute(
            &runtime,
            "INSERT INTO sessions(id,title) VALUES ('imported','Imported')",
            vec![],
        )
        .await;
        execute(&runtime,"INSERT INTO session_documents(id,session_id,body) VALUES ('imported-document','imported','original')",vec![]).await;
        super::notes::select_template(
            &runtime,
            desktop_runtime::SessionId("imported".into()),
            template.clone(),
        )
        .unwrap()
        .receive()
        .await
        .unwrap();
        let memo = execute(
            &runtime,
            "SELECT template_id,body FROM session_documents WHERE id='imported-document'",
            vec![],
        )
        .await;
        assert_eq!(memo[0]["template_id"], template.as_ref());
        assert_eq!(memo[0]["body"], "original");
        runtime.shutdown().await.unwrap();
    });
}

#[test]
fn undoing_a_delete_restores_only_its_tombstoned_rows_and_keeps_the_event_hidden() {
    block_on(async {
        let (_directory, runtime) = start().await;
        execute(
            &runtime,
            "INSERT INTO sessions(id,title,event_json) VALUES ('note','Standup','{\"tracking_id\":\"evt-1\"}')",
            vec![],
        )
        .await;
        execute(&runtime, "INSERT INTO session_documents(id,session_id,body,deleted_at) VALUES ('live','note','{}',NULL),('earlier','note','{}','2020-01-01T00:00:00.000Z')", vec![]).await;
        let id = || SessionId("note".into());
        let tombstone: Arc<str> = "2026-11-17T00:00:00.000Z".into();
        let delete = || undo_delete::soft_delete(&runtime, id(), tombstone.clone());
        assert_eq!(
            delete().unwrap().receive().await.unwrap().as_deref(),
            Some("Standup")
        );
        assert_eq!(delete().unwrap().receive().await.unwrap(), None);
        let ignored = execute(
            &runtime,
            "SELECT value_json FROM app_settings WHERE id='ignored_events'",
            vec![],
        )
        .await;
        assert!(ignored[0]["value_json"].as_str().unwrap().contains("evt-1"));
        assert!(
            undo_delete::restore(&runtime, id(), "2026-11-16T00:00:00.000Z".into())
                .unwrap()
                .receive()
                .await
                .is_err()
        );
        undo_delete::restore(&runtime, id(), tombstone.clone())
            .unwrap()
            .receive()
            .await
            .unwrap();
        let rows = execute(
            &runtime,
            "SELECT id, deleted_at FROM session_documents ORDER BY id",
            vec![],
        )
        .await;
        assert_eq!(rows[0]["deleted_at"], "2020-01-01T00:00:00.000Z");
        assert!(rows[1]["deleted_at"].is_null());
        assert_eq!(
            execute(&runtime, "SELECT deleted_at FROM sessions", vec![]).await[0]["deleted_at"],
            Value::Null
        );
        runtime.shutdown().await.unwrap();
    });
}

#[test]
fn template_route_writes_keep_stored_json_and_settings_consistent() {
    block_on(async {
        let (_directory, runtime) = start().await;
        let id = templates::create(&runtime)
            .unwrap()
            .receive()
            .await
            .unwrap();
        let library = |rows: Vec<Value>| templates::decode_library(&rows);
        let stored = library(execute(&runtime, templates::LIBRARY_SQL, vec![]).await);
        let created = stored
            .templates
            .iter()
            .find(|template| template.id == id)
            .unwrap();
        assert_eq!(created.title.as_ref(), "New Template");
        assert_eq!(
            created.icon,
            super::resource_list::Glyph::template_default()
        );
        templates::save(
            &runtime,
            id.clone(),
            templates::Changes {
                title: Some("Standup".into()),
                targets: Some(vec!["Engineering".into()]),
                sections: Some(vec![templates::Section {
                    title: "Blockers".into(),
                    description: "{{ notes }}".into(),
                }]),
                ..Default::default()
            },
        )
        .unwrap()
        .receive()
        .await
        .unwrap();
        let row = &execute(
            &runtime,
            "SELECT title,description,targets_json,sections_json FROM templates WHERE id=?",
            vec![json!(id)],
        )
        .await[0];
        assert_eq!(row["title"], "Standup");
        assert_eq!(row["description"], "");
        assert_eq!(row["targets_json"], r#"["Engineering"]"#);
        assert_eq!(
            row["sections_json"],
            r#"[{"title":"Blockers","description":"{{ notes }}"}]"#
        );
        execute(
            &runtime,
            "UPDATE templates SET sections_json='{kept' WHERE id=?",
            vec![json!(id)],
        )
        .await;
        let copy = templates::duplicate(&runtime, id.clone())
            .unwrap()
            .receive()
            .await
            .unwrap();
        let row = &execute(
            &runtime,
            "SELECT title,pinned,sections_json FROM templates WHERE id=?",
            vec![json!(copy)],
        )
        .await[0];
        assert_eq!(row["title"], "Standup (Copy)");
        assert_eq!(row["sections_json"], "{kept");
        let updated = |runtime: &RuntimeHandle, id: Arc<str>| {
            let runtime = runtime.clone();
            async move {
                execute(
                    &runtime,
                    "SELECT pinned,pin_order,updated_at FROM templates WHERE id=?",
                    vec![json!(id)],
                )
                .await[0]
                    .clone()
            }
        };
        let before = updated(&runtime, copy.clone()).await;
        for target in [id.clone(), copy.clone()] {
            templates::toggle_favorite(&runtime, target)
                .unwrap()
                .receive()
                .await
                .unwrap();
        }
        let after = updated(&runtime, copy.clone()).await;
        assert_eq!(after["pinned"], 1);
        assert_eq!(after["pin_order"], 2);
        assert_eq!(after["updated_at"], before["updated_at"]);
        templates::toggle_favorite(&runtime, copy.clone())
            .unwrap()
            .receive()
            .await
            .unwrap();
        assert_eq!(updated(&runtime, copy.clone()).await["pin_order"], 0);
        templates::set_default(&runtime, copy.clone())
            .unwrap()
            .receive()
            .await
            .unwrap();
        let stored = library(execute(&runtime, templates::LIBRARY_SQL, vec![]).await);
        assert_eq!(stored.default_id, copy);
        templates::delete(&runtime, copy.clone())
            .unwrap()
            .receive()
            .await
            .unwrap();
        let stored = library(execute(&runtime, templates::LIBRARY_SQL, vec![]).await);
        assert!(stored.default_id.is_empty());
        assert!(stored.templates.iter().all(|template| template.id != copy));
        runtime.shutdown().await.unwrap();
    });
}
