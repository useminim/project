use std::fs;
use std::sync::Arc;

use minim_core::ports::StdFileSystem;
use minim_core::testing::memory::{
    InMemoryDocumentCopies, InMemoryDocumentRepository, InMemoryExecutionLogRepository,
    InMemorySettingsRepository, InMemoryWaitingZoneRepository, InMemoryWorkflowRepository,
};
use minim_core::testing::{FakeConverter, FixedClock, SequentialIds, samples};
use minim_core::{DocumentOrigin, IngestionService, IngestionStores, Reception, WorkflowService};
use serde_json::json;
use tauri::test::mock_builder;

use super::*;
use crate::commands::testing::{call, mock_app};
use crate::commands::workflows::Workflows;

/// Application simulée : un workflow qui range les factures, et une facture
/// déjà rangée par lui.
fn app() -> (
    tempfile::TempDir,
    tauri::App<tauri::test::MockRuntime>,
    tauri::WebviewWindow<tauri::test::MockRuntime>,
) {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FixedClock::new(samples::date(0)));
    let ids = Arc::new(SequentialIds::default());
    let workflows_repository = Arc::new(InMemoryWorkflowRepository::default());
    let documents = Arc::new(InMemoryDocumentRepository::default());
    let logs = Arc::new(InMemoryExecutionLogRepository::default());
    let ingestion = IngestionService::new(
        IngestionStores {
            documents: documents.clone(),
            waiting_zone: Arc::new(InMemoryWaitingZoneRepository::default()),
            workflows: workflows_repository.clone(),
            logs: logs.clone(),
            copies: Arc::new(InMemoryDocumentCopies::default()),
        },
        Arc::new(StdFileSystem),
        Arc::new(FakeConverter::default()),
        clock.clone(),
        ids.clone(),
        Arc::new(|date: jiff::Timestamp| date.to_zoned_datetime(jiff::tz::TimeZone::UTC).date()),
    );
    let history = HistoryService::new(
        logs,
        documents,
        Arc::new(InMemorySettingsRepository::default()),
        Arc::new(StdFileSystem),
        clock.clone(),
    );
    let workflows = WorkflowService::new(workflows_repository, clock, ids);
    let (app, window) = mock_app(
        mock_builder()
            .manage(Workflows(Some(workflows)))
            .manage(History(Some(history))),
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
        "actions": [{ "type": "move", "destination": dir.path().join("Comptabilité"), "create_folders": true }]
    });
    call(&window, "create_workflow", json!({ "draft": draft })).unwrap();
    let file = dir.path().join("facture.pdf");
    fs::write(&file, "contenu").unwrap();
    let Reception::Accepted(document) = ingestion.receive(&file, DocumentOrigin::Manual).unwrap()
    else {
        panic!("document non accepté");
    };
    ingestion.process(document.id).unwrap();
    (dir, app, window)
}

#[test]
fn lists_then_undoes_an_execution() {
    let (dir, _app, window) = app();

    let entries = call(&window, "list_executions", json!({ "query": {} })).unwrap();
    assert_eq!(entries[0]["document_name"], "facture.pdf");
    assert_eq!(entries[0]["undoable"], true);
    assert!(
        !entries
            .to_string()
            .contains(&dir.path().to_string_lossy().into_owned())
    );

    call(&window, "undo_execution", json!({ "id": entries[0]["id"] })).unwrap();

    assert!(dir.path().join("facture.pdf").is_file());
    let entries = call(
        &window,
        "list_executions",
        json!({ "query": { "status": "undone" } }),
    )
    .unwrap();
    assert_eq!(entries[0]["status"], "undone");
}

#[test]
fn explains_why_an_undo_is_refused() {
    let (dir, _app, window) = app();
    let entries = call(&window, "list_executions", json!({ "query": {} })).unwrap();
    fs::write(dir.path().join("facture.pdf"), "un autre fichier").unwrap();

    let error = call(&window, "undo_execution", json!({ "id": entries[0]["id"] })).unwrap_err();

    assert_eq!(error["code"], "undo_refused");
    assert_eq!(error["details"]["reason"], "original_location_taken");
}

#[test]
fn reads_and_changes_the_retention() {
    let (_dir, _app, window) = app();

    assert_eq!(
        call(&window, "get_history_retention", json!({})).unwrap(),
        90
    );
    call(&window, "set_history_retention", json!({ "days": 30 })).unwrap();
    assert_eq!(
        call(&window, "get_history_retention", json!({})).unwrap(),
        30
    );
    let error = call(&window, "set_history_retention", json!({ "days": 0 })).unwrap_err();
    assert_eq!(error["code"], "validation_failed");
}
