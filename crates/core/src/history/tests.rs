use std::fs;

use jiff::{SignedDuration, Timestamp};
use serde_json::json;

use super::*;
use crate::document::{DocumentOrigin, DocumentStatus};
use crate::id::DocumentId;
use crate::ingestion::{IngestionService, IngestionStores, Processing, Reception};
use crate::ports::StdFileSystem;
use crate::service::{WorkflowDraft, WorkflowService};
use crate::testing::memory::{
    InMemoryDocumentCopies, InMemoryDocumentRepository, InMemoryExecutionLogRepository,
    InMemorySettingsRepository, InMemoryWaitingZoneRepository, InMemoryWorkflowRepository,
};
use crate::testing::{FakeConverter, FixedClock, SequentialIds, samples};

struct Fixture {
    history: HistoryService,
    ingestion: IngestionService,
    workflows: WorkflowService,
    logs: Arc<InMemoryExecutionLogRepository>,
    documents: Arc<InMemoryDocumentRepository>,
    dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let clock = Arc::new(FixedClock::new(samples::date(0)));
    let ids = Arc::new(SequentialIds::default());
    let workflow_repository = Arc::new(InMemoryWorkflowRepository::default());
    let documents = Arc::new(InMemoryDocumentRepository::default());
    let logs = Arc::new(InMemoryExecutionLogRepository::default());
    let ingestion = IngestionService::new(
        IngestionStores {
            documents: documents.clone(),
            waiting_zone: Arc::new(InMemoryWaitingZoneRepository::default()),
            workflows: workflow_repository.clone(),
            logs: logs.clone(),
            copies: Arc::new(InMemoryDocumentCopies::default()),
        },
        Arc::new(StdFileSystem),
        Arc::new(FakeConverter::default()),
        clock.clone(),
        ids.clone(),
        Arc::new(|date: Timestamp| date.to_zoned_datetime(jiff::tz::TimeZone::UTC).date()),
    );
    let history = HistoryService::new(
        logs.clone(),
        documents.clone(),
        Arc::new(InMemorySettingsRepository::default()),
        Arc::new(StdFileSystem),
        clock.clone(),
    );
    Fixture {
        history,
        ingestion,
        workflows: WorkflowService::new(workflow_repository, clock, ids),
        logs,
        documents,
        dir: tempfile::tempdir().unwrap(),
    }
}

/// Workflow des factures avec ces actions.
fn invoices(actions: serde_json::Value) -> WorkflowDraft {
    serde_json::from_value(json!({
        "name": "Factures",
        "enabled": true,
        "continue_on_match": false,
        "trigger": {
            "match": "all",
            "conditions": [{ "type": "file_name_contains", "value": "facture" }],
            "source": "manual"
        },
        "actions": actions
    }))
    .unwrap()
}

/// Dépose `facture.pdf` et le traite ; renvoie le document et son exécution.
fn processed(f: &Fixture, actions: serde_json::Value) -> (DocumentId, RunId, PathBuf) {
    f.workflows.create(invoices(actions)).unwrap();
    let file = f.dir.path().join("facture.pdf");
    fs::write(&file, "contenu de la facture").unwrap();
    let Reception::Accepted(document) = f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap()
    else {
        panic!("document non accepté");
    };
    let Processing::Processed { runs } = f.ingestion.process(document.id).unwrap() else {
        panic!("document non traité");
    };
    (document.id, runs[0], file)
}

fn rename_and_move(f: &Fixture) -> serde_json::Value {
    json!([
        { "type": "rename", "template": "Facture classée.pdf" },
        { "type": "move", "destination": f.dir.path().join("Comptabilité"), "create_folders": true }
    ])
}

#[test]
fn puts_a_renamed_and_moved_file_back_where_it_was() {
    let f = fixture();
    let (document, run, original) = processed(&f, rename_and_move(&f));
    let moved = f.dir.path().join("Comptabilité/Facture classée.pdf");
    assert!(moved.is_file());

    f.history.undo(run).unwrap();

    assert!(original.is_file());
    assert!(!moved.exists());
    let log = f.logs.get(run).unwrap().unwrap();
    assert_eq!(log.status, ExecutionStatus::Undone);
    assert_eq!(log.undone_at, Some(samples::date(0)));
    let document = f.documents.get(document).unwrap().unwrap();
    assert_eq!(document.path, original);
    assert_eq!(document.status, DocumentStatus::Processed);
}

#[test]
fn removes_the_files_a_conversion_produced() {
    let f = fixture();
    let (_, run, original) = processed(&f, json!([{ "type": "convert", "to": "png" }]));
    let pages: Vec<_> = fs::read_dir(f.dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "png"))
        .collect();
    assert_eq!(pages.len(), 2);

    f.history.undo(run).unwrap();

    assert!(pages.iter().all(|page| !page.exists()));
    assert!(original.is_file(), "l'original n'est pas touché");
}

#[test]
fn refuses_when_a_produced_file_changed_and_undoes_nothing() {
    let f = fixture();
    // La copie ne crée pas son dossier de destination.
    fs::create_dir_all(f.dir.path().join("Sauvegarde")).unwrap();
    let (_, run, original) = processed(
        &f,
        json!([
            { "type": "rename", "template": "Facture classée.pdf" },
            { "type": "copy", "destination": f.dir.path().join("Sauvegarde") }
        ]),
    );
    fs::write(
        f.dir.path().join("Sauvegarde/Facture classée.pdf"),
        "modifié",
    )
    .unwrap();

    assert!(matches!(
        f.history.undo(run),
        Err(UndoError::Refused(UndoRefusal::ProducedFileChanged))
    ));

    assert!(
        f.dir.path().join("Facture classée.pdf").is_file(),
        "le renommage n'est pas défait"
    );
    assert!(!original.exists());
    assert_eq!(
        f.logs.get(run).unwrap().unwrap().status,
        ExecutionStatus::Success
    );
}

#[test]
fn refuses_when_a_produced_file_is_gone() {
    let f = fixture();
    let (_, run, _) = processed(&f, rename_and_move(&f));
    fs::remove_file(f.dir.path().join("Comptabilité/Facture classée.pdf")).unwrap();

    assert!(matches!(
        f.history.undo(run),
        Err(UndoError::Refused(UndoRefusal::ProducedFileMissing))
    ));
}

#[test]
fn refuses_when_the_original_location_is_taken() {
    let f = fixture();
    let (_, run, original) = processed(&f, rename_and_move(&f));
    fs::write(&original, "un autre document").unwrap();

    assert!(matches!(
        f.history.undo(run),
        Err(UndoError::Refused(UndoRefusal::OriginalLocationTaken))
    ));

    assert!(
        f.dir
            .path()
            .join("Comptabilité/Facture classée.pdf")
            .is_file()
    );
    assert_eq!(fs::read_to_string(&original).unwrap(), "un autre document");
}

#[test]
fn undoes_an_execution_only_once() {
    let f = fixture();
    let (_, run, _) = processed(&f, rename_and_move(&f));
    f.history.undo(run).unwrap();

    assert!(matches!(
        f.history.undo(run),
        Err(UndoError::Refused(UndoRefusal::NotUndoable))
    ));
    assert!(matches!(
        f.history.undo(samples::run_id(999)),
        Err(UndoError::UnknownRun)
    ));
}

#[test]
fn treats_a_case_only_rename_as_the_same_file() {
    assert!(same_file_other_case(
        Path::new("/a/facture.pdf"),
        Path::new("/a/Facture.pdf")
    ));
    assert!(!same_file_other_case(
        Path::new("/a/facture.pdf"),
        Path::new("/b/Facture.pdf")
    ));
    assert!(!same_file_other_case(
        Path::new("/a/facture.pdf"),
        Path::new("/a/facture.pdf")
    ));
}

#[test]
fn lists_executions_without_any_path() {
    let f = fixture();
    let (_, run, _) = processed(&f, rename_and_move(&f));

    let entries = f.history.search(&ExecutionLogQuery::default()).unwrap();

    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.id, run);
    assert_eq!(entry.document_name.as_deref(), Some("Facture classée.pdf"));
    assert!(entry.undoable);
    assert_eq!(
        entry
            .actions
            .iter()
            .map(|action| action.files)
            .collect::<Vec<_>>(),
        [1, 1]
    );
    let json = serde_json::to_string(&entries).unwrap();
    assert!(
        !json.contains(&f.dir.path().to_string_lossy().into_owned()),
        "{json}"
    );

    f.history.undo(run).unwrap();
    let entry = &f.history.search(&ExecutionLogQuery::default()).unwrap()[0];
    assert_eq!(entry.status, ExecutionStatus::Undone);
    assert!(!entry.undoable);
}

#[test]
fn keeps_the_journal_for_the_chosen_duration() {
    let f = fixture();
    assert_eq!(f.history.retention_days().unwrap(), DEFAULT_RETENTION_DAYS);
    for (n, days_ago) in [(1, 200), (2, 40), (3, 1)] {
        f.logs
            .append(&samples::execution_log(
                samples::run_id(n),
                samples::document_id(n),
                samples::date(0) - SignedDuration::from_hours(24 * days_ago),
            ))
            .unwrap();
    }

    assert_eq!(f.history.purge().unwrap(), 1, "plus de 90 jours");
    f.history.set_retention_days(30).unwrap();
    assert_eq!(f.history.retention_days().unwrap(), 30);
    assert_eq!(f.history.purge().unwrap(), 1, "plus de 30 jours");
    assert_eq!(f.logs.recent(10).unwrap().len(), 1);

    assert!(matches!(
        f.history.set_retention_days(0),
        Err(RetentionError::OutOfRange)
    ));
    assert!(matches!(
        f.history.set_retention_days(MAX_RETENTION_DAYS + 1),
        Err(RetentionError::OutOfRange)
    ));
}
