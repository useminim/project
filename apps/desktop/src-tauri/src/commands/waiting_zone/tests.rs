use std::fs;
use std::sync::Arc;

use minim_core::ports::StdFileSystem;
use minim_core::testing::memory::{
    InMemoryDocumentCopies, InMemoryDocumentRepository, InMemoryExecutionLogRepository,
    InMemoryWaitingZoneRepository, InMemoryWorkflowRepository,
};
use minim_core::testing::{FakeConverter, FixedClock, SequentialIds, samples};
use minim_core::{DocumentOrigin, IngestionStores, Reception, WorkflowService};
use serde_json::{Value, json};
use tauri::test::{get_ipc_response, mock_builder};

use super::*;
use crate::commands::testing::{call, mock_app};
use crate::commands::workflows::Workflows;

/// Application simulée avec une zone d'attente en mémoire et un workflow
/// qui range les factures dans `Comptabilité`.
fn app(
    dir: &std::path::Path,
) -> (
    tauri::App<tauri::test::MockRuntime>,
    tauri::WebviewWindow<tauri::test::MockRuntime>,
    IngestionService,
) {
    let clock = Arc::new(FixedClock::new(samples::date(0)));
    let ids = Arc::new(SequentialIds::default());
    let workflow_repository = Arc::new(InMemoryWorkflowRepository::default());
    let workflows = WorkflowService::new(workflow_repository.clone(), clock.clone(), ids.clone());
    let service = IngestionService::new(
        IngestionStores {
            documents: Arc::new(InMemoryDocumentRepository::default()),
            waiting_zone: Arc::new(InMemoryWaitingZoneRepository::default()),
            workflows: workflow_repository,
            logs: Arc::new(InMemoryExecutionLogRepository::default()),
            copies: Arc::new(InMemoryDocumentCopies::default()),
        },
        Arc::new(StdFileSystem),
        Arc::new(FakeConverter::default()),
        clock,
        ids,
        Arc::new(|date: jiff::Timestamp| date.to_zoned_datetime(jiff::tz::TimeZone::UTC).date()),
    );
    let (app, window) = mock_app(
        mock_builder()
            .manage(Workflows(Some(workflows)))
            .manage(WaitingZone(Some(service.clone()))),
    );
    let draft = json!({
        "name": "Factures",
        "enabled": true,
        "continue_on_match": false,
        "trigger": {
            "match": "all",
            "conditions": [{ "type": "file_name_contains", "value": "facture" }],
            "source": "manual"
        },
        "actions": [{ "type": "move", "destination": dir.join("Comptabilité"), "create_folders": true }]
    });
    call(&window, "create_workflow", json!({ "draft": draft })).unwrap();
    (app, window, service)
}

/// Dépose `name` et le traite : sans correspondance, il part en attente.
fn waiting(service: &IngestionService, dir: &std::path::Path, name: &str) -> Value {
    let path = dir.join(name);
    fs::write(&path, "contenu").unwrap();
    let Reception::Accepted(document) = service.receive(&path, DocumentOrigin::Manual).unwrap()
    else {
        panic!("document non accepté");
    };
    service.process(document.id).unwrap();
    serde_json::to_value(document.id).unwrap()
}

#[test]
fn lists_then_applies_a_chosen_workflow() {
    let dir = tempfile::tempdir().unwrap();
    let (_app, window, service) = app(dir.path());
    let id = waiting(&service, dir.path(), "scan-12.pdf");

    let items = call(&window, "list_waiting_documents", json!({})).unwrap();
    assert_eq!(items[0]["document"]["name"], "scan-12.pdf");
    assert_eq!(items[0]["reason"]["type"], "no_match");
    assert!(
        !items
            .to_string()
            .contains(&dir.path().to_string_lossy().into_owned()),
        "aucun chemin n'est transmis"
    );

    let workflows = call(&window, "list_workflows", json!({})).unwrap();
    let outcome = call(
        &window,
        "apply_workflow_to_document",
        json!({ "id": id, "workflowId": workflows[0]["id"] }),
    )
    .unwrap();

    assert_eq!(outcome["kind"], "processed");
    assert!(dir.path().join("Comptabilité/scan-12.pdf").is_file());
    assert_eq!(
        call(&window, "list_waiting_documents", json!({})).unwrap(),
        json!([])
    );
}

#[test]
fn removes_a_document_from_the_list_without_touching_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let (_app, window, service) = app(dir.path());
    let id = waiting(&service, dir.path(), "courrier.pdf");

    call(&window, "remove_from_waiting_zone", json!({ "id": id })).unwrap();

    assert_eq!(
        call(&window, "list_waiting_documents", json!({})).unwrap(),
        json!([])
    );
    assert!(dir.path().join("courrier.pdf").is_file());
    let again = call(&window, "remove_from_waiting_zone", json!({ "id": id })).unwrap_err();
    assert_eq!(again["code"], "conflict");
}

#[test]
fn sends_the_preview_as_raw_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let (_app, window, service) = app(dir.path());
    let id = waiting(&service, dir.path(), "courrier.pdf");

    let response = get_ipc_response(
        &window,
        tauri::webview::InvokeRequest {
            cmd: "preview_waiting_document".into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: if cfg!(windows) {
                "http://tauri.localhost"
            } else {
                "tauri://localhost"
            }
            .parse()
            .unwrap(),
            body: tauri::ipc::InvokeBody::Json(json!({ "id": id })),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.to_owned(),
        },
    )
    .unwrap();

    let tauri::ipc::InvokeResponseBody::Raw(bytes) = response else {
        panic!("réponse inattendue : {response:?}");
    };
    assert_eq!(bytes, b"image-1-60");
}

#[test]
fn reports_an_unknown_document() {
    let dir = tempfile::tempdir().unwrap();
    let (_app, window, _service) = app(dir.path());

    let error = call(
        &window,
        "process_document_again",
        json!({ "id": serde_json::to_value(samples::document_id(9)).unwrap() }),
    )
    .unwrap_err();

    assert_eq!(error["code"], "not_found");
}
