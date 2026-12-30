use std::fs;
use std::sync::mpsc;
use std::time::Duration;

use minim_core::ports::{DocumentRepository as _, StdFileSystem};
use minim_core::testing::memory::{
    InMemoryDocumentCopies, InMemoryDocumentRepository, InMemoryExecutionLogRepository,
    InMemoryWaitingZoneRepository, InMemoryWorkflowRepository,
};
use minim_core::testing::{FakeConverter, FixedClock, SequentialIds, samples};
use minim_core::{DocumentStatus, IngestionStores, WorkflowDraft, WorkflowService};
use serde_json::json;

use super::*;

struct Fixture {
    service: IngestionService,
    documents: Arc<InMemoryDocumentRepository>,
    dir: tempfile::TempDir,
}

/// Service d'ingestion en mémoire, avec un workflow qui range les factures
/// PDF dans `Comptabilité`.
fn fixture() -> Fixture {
    let clock = Arc::new(FixedClock::new(samples::date(0)));
    let ids = Arc::new(SequentialIds::default());
    let workflow_repository = Arc::new(InMemoryWorkflowRepository::default());
    let documents = Arc::new(InMemoryDocumentRepository::default());
    let service = IngestionService::new(
        IngestionStores {
            documents: documents.clone(),
            waiting_zone: Arc::new(InMemoryWaitingZoneRepository::default()),
            workflows: workflow_repository.clone(),
            logs: Arc::new(InMemoryExecutionLogRepository::default()),
            copies: Arc::new(InMemoryDocumentCopies::default()),
        },
        Arc::new(StdFileSystem),
        Arc::new(FakeConverter::default()),
        clock.clone(),
        ids.clone(),
        Arc::new(|date: jiff::Timestamp| date.to_zoned_datetime(jiff::tz::TimeZone::UTC).date()),
    );
    let dir = tempfile::tempdir().unwrap();
    let draft: WorkflowDraft = serde_json::from_value(json!({
        "name": "Factures",
        "enabled": true,
        "continue_on_match": false,
        "trigger": {
            "match": "all",
            "conditions": [{ "type": "file_name_contains", "value": "facture" }],
            "source": "manual"
        },
        "actions": [{
            "type": "move",
            "destination": dir.path().join("Comptabilité"),
            "create_folders": true
        }]
    }))
    .unwrap();
    WorkflowService::new(workflow_repository, clock, ids)
        .create(draft)
        .unwrap();
    Fixture {
        service,
        documents,
        dir,
    }
}

fn write(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, content).unwrap();
    path
}

/// Exécute le lot et renvoie son résumé et les événements d'avancement.
fn run(
    f: &Fixture,
    limits: IngestionLimits,
    work: Work,
    cancelled: bool,
) -> (IngestionSummary, Vec<IngestionProgress>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let emit: Emit = Arc::new(move |event| {
        if let IngestionEvent::Progress(progress) = event {
            sink.lock().unwrap().push(progress);
        }
    });
    let summary = run_batch(&f.service, limits, 7, work, &|| cancelled, &emit);
    let events = events.lock().unwrap().clone();
    (summary, events)
}

#[test]
fn processes_a_mixed_batch_and_summarizes_it() {
    let f = fixture();
    let paths = vec![
        write(f.dir.path(), "facture-1.pdf", "un"),
        write(f.dir.path(), "courrier.pdf", "deux"),
        write(f.dir.path(), "facture-1 (copie).pdf", "un"),
        write(f.dir.path(), "archive.zip", "zip"),
        write(f.dir.path(), "mail.MSG", "msg"),
        f.dir.path().join("absent.pdf"),
    ];

    let (summary, events) = run(&f, IngestionLimits::default(), Work::Files(paths), false);

    assert_eq!(
        summary,
        IngestionSummary {
            batch: 7,
            total: 6,
            processed: 1,
            waiting: 1,
            already_in_progress: 1,
            unsupported: 2,
            unsupported_extensions: vec!["msg".to_owned(), "zip".to_owned()],
            missing: 1,
            ..IngestionSummary::default()
        }
    );
    assert_eq!(events.len(), 6, "un événement par fichier");
    assert_eq!(events.last().unwrap().done, 6);
    assert!(events.iter().all(|event| event.total == 6));
    assert!(
        events.iter().all(|event| !event.name.contains('/')),
        "seul le nom du fichier est transmis"
    );
    assert!(f.dir.path().join("Comptabilité/facture-1.pdf").is_file());
}

#[test]
fn refuses_a_file_larger_than_the_limit() {
    let f = fixture();
    let limits = IngestionLimits {
        max_file_bytes: 3,
        ..IngestionLimits::default()
    };
    let paths = vec![write(f.dir.path(), "facture.pdf", "trop long")];

    let (summary, events) = run(&f, limits, Work::Files(paths), false);

    assert_eq!(summary.too_large, 1);
    assert_eq!(events[0].outcome, FileOutcome::TooLarge);
    assert_eq!(
        f.documents.list_by_status(DocumentStatus::Pending).unwrap(),
        []
    );
}

#[test]
fn sets_aside_the_documents_of_a_cancelled_batch() {
    let f = fixture();
    let paths = vec![write(f.dir.path(), "facture.pdf", "contenu")];

    let (summary, _) = run(&f, IngestionLimits::default(), Work::Files(paths), true);

    assert_eq!(summary.cancelled, 1);
    assert!(f.dir.path().join("facture.pdf").is_file(), "rien n'a bougé");
    assert_eq!(
        f.documents.list_by_status(DocumentStatus::Pending).unwrap(),
        []
    );
}

#[test]
fn processes_documents_left_pending() {
    let f = fixture();
    let file = write(f.dir.path(), "facture.pdf", "contenu");
    let Reception::Accepted(document) = f.service.receive(&file, DocumentOrigin::Manual).unwrap()
    else {
        panic!("document non accepté");
    };

    let (summary, _) = run(
        &f,
        IngestionLimits::default(),
        Work::Documents(vec![document.id]),
        false,
    );

    assert_eq!(summary.processed, 1);
    assert_eq!(
        f.documents.get(document.id).unwrap().unwrap().status,
        DocumentStatus::Processed
    );
}

#[test]
fn runs_batches_on_its_own_thread_and_reports_the_end() {
    let f = fixture();
    let (sender, receiver) = mpsc::channel();
    let emit: Emit = Arc::new(move |event| {
        if let IngestionEvent::Finished(summary) = event {
            sender.send(summary).unwrap();
        }
    });
    let queue = IngestionQueue::start(f.service.clone(), IngestionLimits::default(), emit).unwrap();
    let file = write(f.dir.path(), "facture.pdf", "contenu");

    let batch = queue.submit(Work::Files(vec![file])).unwrap();
    let summary = receiver.recv_timeout(Duration::from_secs(10)).unwrap();

    assert_eq!(summary.batch, batch);
    assert_eq!(summary.processed, 1);
    assert_eq!(queue.submit(Work::Files(Vec::new())).unwrap(), batch + 1);
}

#[test]
fn walks_a_dropped_folder() {
    let f = fixture();
    let folder = f.dir.path().join("Scans");
    fs::create_dir_all(folder.join("2026")).unwrap();
    write(&folder.join("2026"), "facture-1.pdf", "un");
    write(&folder, "courrier.pdf", "deux");
    write(&folder, ".DS_Store", "système");

    let (summary, events) = run(
        &f,
        IngestionLimits::default(),
        Work::Files(vec![folder]),
        false,
    );

    assert_eq!(summary.total, 2, "le fichier caché est ignoré");
    assert_eq!(summary.processed, 1);
    assert_eq!(summary.waiting, 1);
    assert_eq!(events.len(), 2);
}
