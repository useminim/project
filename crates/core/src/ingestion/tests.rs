use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use jiff::Timestamp;
use serde_json::json;

use super::*;
use crate::execution::OperationKind;
use crate::execution::{ActionRecord, FileOperation, Fingerprint};
use crate::ports::{FileMetadata, StdFileSystem};
use crate::service::{WorkflowDraft, WorkflowService};
use crate::testing::memory::{
    InMemoryDocumentCopies, InMemoryDocumentRepository, InMemoryExecutionLogRepository,
    InMemoryWaitingZoneRepository, InMemoryWorkflowRepository,
};
use crate::testing::{FakeConverter, FixedClock, SequentialIds, samples};

struct Fixture {
    ingestion: IngestionService,
    workflows: WorkflowService,
    documents: Arc<InMemoryDocumentRepository>,
    waiting_zone: Arc<InMemoryWaitingZoneRepository>,
    logs: Arc<InMemoryExecutionLogRepository>,
    copies: Arc<InMemoryDocumentCopies>,
    dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    fixture_with(Arc::new(StdFileSystem))
}

fn fixture_with(fs: Arc<dyn FileSystem>) -> Fixture {
    let clock = Arc::new(FixedClock::new(samples::date(0)));
    let ids = Arc::new(SequentialIds::default());
    let workflow_repository = Arc::new(InMemoryWorkflowRepository::default());
    let workflows = WorkflowService::new(workflow_repository.clone(), clock.clone(), ids.clone());
    let documents = Arc::new(InMemoryDocumentRepository::default());
    let waiting_zone = Arc::new(InMemoryWaitingZoneRepository::default());
    let logs = Arc::new(InMemoryExecutionLogRepository::default());
    let copies = Arc::new(InMemoryDocumentCopies::default());
    let ingestion = IngestionService::new(
        IngestionStores {
            documents: documents.clone(),
            waiting_zone: waiting_zone.clone(),
            workflows: workflow_repository,
            logs: logs.clone(),
            copies: copies.clone(),
        },
        fs,
        Arc::new(FakeConverter::default()),
        clock,
        ids,
        Arc::new(|date: Timestamp| date.to_zoned_datetime(jiff::tz::TimeZone::UTC).date()),
    );
    Fixture {
        ingestion,
        workflows,
        documents,
        waiting_zone,
        logs,
        copies,
        dir: tempfile::tempdir().unwrap(),
    }
}

/// Workflow qui range les PDF dont le nom contient « facture » dans `folder`.
fn invoices(folder: &Path, create_folders: bool) -> WorkflowDraft {
    serde_json::from_value(json!({
        "name": "Factures",
        "enabled": true,
        "continue_on_match": false,
        "trigger": {
            "match": "all",
            "conditions": [
                { "type": "file_name_contains", "value": "facture" },
                { "type": "file_extension_is", "values": ["pdf"] }
            ],
            "source": "manual"
        },
        "actions": [
            { "type": "move", "destination": folder, "create_folders": create_folders }
        ]
    }))
    .unwrap()
}

fn write(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, content).unwrap();
    path
}

fn accepted(reception: Reception) -> DocumentId {
    match reception {
        Reception::Accepted(summary) => summary.id,
        other => panic!("réception inattendue : {other:?}"),
    }
}

#[test]
fn executes_the_matching_workflow_and_logs_it() {
    let f = fixture();
    let archive = f.dir.path().join("Comptabilité");
    f.workflows.create(invoices(&archive, true)).unwrap();
    let file = write(f.dir.path(), "facture-mars.pdf", "contenu");

    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());
    let outcome = f.ingestion.process(id).unwrap();

    let Processing::Processed { runs } = outcome else {
        panic!("traitement inattendu : {outcome:?}");
    };
    assert_eq!(runs.len(), 1);
    assert!(archive.join("facture-mars.pdf").is_file());
    let document = f.documents.get(id).unwrap().unwrap();
    assert_eq!(document.status, DocumentStatus::Processed);
    assert_eq!(document.path, archive.join("facture-mars.pdf"));
    assert_eq!(f.logs.for_document(id).unwrap()[0].id, runs[0]);
    assert_eq!(f.waiting_zone.list().unwrap(), []);
}

#[test]
fn sends_a_document_without_match_to_the_waiting_zone() {
    let f = fixture();
    f.workflows
        .create(invoices(&f.dir.path().join("Comptabilité"), true))
        .unwrap();
    let file = write(f.dir.path(), "courrier.pdf", "contenu");

    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());

    assert_eq!(
        f.ingestion.process(id).unwrap(),
        Processing::Waiting(WaitingReason::NoMatch)
    );
    assert_eq!(f.waiting_zone.list().unwrap()[0].document_id, id);
    assert_eq!(
        f.documents.get(id).unwrap().unwrap().status,
        DocumentStatus::Waiting
    );
    assert!(file.is_file(), "le fichier n'a pas bougé");
}

#[test]
fn refuses_an_unsupported_format_without_recording_it() {
    let f = fixture();
    let archive = write(f.dir.path(), "dossier.ZIP", "zip");
    let readme = write(f.dir.path(), "LISEZMOI", "texte");

    assert_eq!(
        f.ingestion
            .receive(&archive, DocumentOrigin::Manual)
            .unwrap(),
        Reception::Unsupported {
            extension: Some("zip".to_owned())
        }
    );
    assert_eq!(
        f.ingestion
            .receive(&readme, DocumentOrigin::Manual)
            .unwrap(),
        Reception::Unsupported { extension: None }
    );
    assert_eq!(
        f.documents.list_by_status(DocumentStatus::Pending).unwrap(),
        []
    );
}

#[test]
fn refuses_a_folder_and_a_missing_file() {
    let f = fixture();

    assert!(matches!(
        f.ingestion.receive(f.dir.path(), DocumentOrigin::Manual),
        Err(IngestionError::NotAFile)
    ));
    assert!(matches!(
        f.ingestion
            .receive(&f.dir.path().join("absent.pdf"), DocumentOrigin::Manual),
        Err(IngestionError::File(_))
    ));
}

#[test]
fn skips_a_duplicate_that_is_still_in_progress() {
    let f = fixture();
    let first = write(f.dir.path(), "facture.pdf", "même contenu");
    let copy = write(f.dir.path(), "facture (copie).pdf", "même contenu");

    accepted(f.ingestion.receive(&first, DocumentOrigin::Manual).unwrap());

    assert_eq!(
        f.ingestion.receive(&copy, DocumentOrigin::Manual).unwrap(),
        Reception::AlreadyInProgress
    );
    assert_eq!(
        f.documents
            .list_by_status(DocumentStatus::Pending)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn puts_a_duplicate_of_a_processed_document_in_the_waiting_zone() {
    let f = fixture();
    let archive = f.dir.path().join("Comptabilité");
    f.workflows.create(invoices(&archive, true)).unwrap();
    let first = write(f.dir.path(), "facture.pdf", "même contenu");
    let original = accepted(f.ingestion.receive(&first, DocumentOrigin::Manual).unwrap());
    f.ingestion.process(original).unwrap();
    let copy = write(f.dir.path(), "facture (copie).pdf", "même contenu");

    let reception = f.ingestion.receive(&copy, DocumentOrigin::Manual).unwrap();

    let Reception::AlreadyProcessed {
        document: summary,
        original_id: original_of,
    } = reception
    else {
        panic!("réception inattendue : {reception:?}");
    };
    assert_eq!(original_of, original);
    assert_eq!(summary.status, DocumentStatus::Waiting);
    assert_eq!(
        f.waiting_zone.list().unwrap()[0].reason,
        WaitingReason::AlreadyProcessed {
            original_id: original
        }
    );
    assert!(copy.is_file(), "le doublon n'est pas traité");

    // « Traiter quand même » : le doublon est traité, et quitte la zone.
    let outcome = f.ingestion.process(summary.id).unwrap();
    assert!(
        matches!(outcome, Processing::Processed { .. }),
        "{outcome:?}"
    );
    assert_eq!(f.waiting_zone.list().unwrap(), []);
    assert!(archive.join("facture (copie).pdf").is_file());
}

#[test]
fn sends_a_document_to_the_waiting_zone_when_an_action_fails() {
    let f = fixture();
    // Dossier de destination absent, et sa création n'est pas demandée.
    let workflow = f
        .workflows
        .create(invoices(&f.dir.path().join("Absent"), false))
        .unwrap();
    let file = write(f.dir.path(), "facture.pdf", "contenu");
    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());

    let outcome = f.ingestion.process(id).unwrap();

    let log = &f.logs.for_document(id).unwrap()[0];
    assert_eq!(log.status, ExecutionStatus::Failed);
    assert_eq!(
        outcome,
        Processing::Waiting(WaitingReason::ActionFailed {
            workflow_id: workflow.id,
            run_id: log.id,
        })
    );
    assert!(file.is_file(), "le fichier est resté à sa place");
}

#[test]
fn reports_a_file_that_disappeared_before_processing() {
    let f = fixture();
    f.workflows
        .create(invoices(&f.dir.path().join("Comptabilité"), true))
        .unwrap();
    let file = write(f.dir.path(), "facture.pdf", "contenu");
    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());
    fs::remove_file(&file).unwrap();

    assert_eq!(f.ingestion.process(id).unwrap(), Processing::Missing);
    assert_eq!(
        f.documents.get(id).unwrap().unwrap().status,
        DocumentStatus::Failed
    );
    assert_eq!(f.waiting_zone.list().unwrap(), []);
}

#[test]
fn does_not_process_a_document_twice() {
    let f = fixture();
    let file = write(f.dir.path(), "facture.pdf", "contenu");
    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());
    f.ingestion.process(id).unwrap();
    f.documents
        .update_status(id, DocumentStatus::Ignored)
        .unwrap();

    assert!(matches!(
        f.ingestion.process(id),
        Err(IngestionError::NotProcessable(DocumentStatus::Ignored))
    ));
    assert!(matches!(
        f.ingestion.process(samples::document_id(999)),
        Err(IngestionError::UnknownDocument)
    ));
}

#[test]
fn resumes_interrupted_documents_without_redoing_logged_actions() {
    let f = fixture();
    // Interrompu avant toute action : à traiter de nouveau.
    let mut untouched = samples::document(samples::document_id(1), 1);
    untouched.status = DocumentStatus::Processing;
    // Interrompu après une exécution réussie, inscrite au journal.
    let mut done = samples::document(samples::document_id(2), 2);
    done.status = DocumentStatus::Processing;
    let moved_to = PathBuf::from("/archives/facture-2.pdf");
    let mut log = samples::execution_log(samples::run_id(1), done.id, samples::date(3));
    log.status = ExecutionStatus::Success;
    log.actions = vec![ActionRecord {
        kind: crate::action::ActionKind::Move,
        status: ActionStatus::Success,
        duration_ms: 3,
        operations: vec![FileOperation {
            kind: OperationKind::Move,
            from: done.path.clone(),
            to: moved_to.clone(),
            fingerprint: Fingerprint::of(b"contenu"),
        }],
    }];
    // Reçu mais pas encore traité : à traiter aussi.
    let received = samples::document(samples::document_id(3), 3);
    for document in [&untouched, &done, &received] {
        f.documents.save(document).unwrap();
    }
    f.logs.append(&log).unwrap();

    assert_eq!(
        f.ingestion.resume_interrupted().unwrap(),
        [untouched.id, received.id]
    );

    assert_eq!(
        f.documents.get(untouched.id).unwrap().unwrap().status,
        DocumentStatus::Pending
    );
    let done = f.documents.get(done.id).unwrap().unwrap();
    assert_eq!(done.status, DocumentStatus::Processed);
    assert_eq!(done.path, moved_to);
}

/// Disque réel, sauf que les `changes` premières lectures des propriétés
/// d'un fichier annoncent une taille différente : le fichier semble modifié
/// juste avant d'agir.
struct ChangingFile {
    changes: AtomicUsize,
}

impl ChangingFile {
    fn new(changes: usize) -> Self {
        Self {
            changes: AtomicUsize::new(changes),
        }
    }
}

impl FileSystem for ChangingFile {
    fn metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        let mut metadata = StdFileSystem.metadata(path)?;
        let remaining = self.changes.load(Ordering::SeqCst);
        if metadata.is_file && remaining > 0 {
            self.changes.store(remaining - 1, Ordering::SeqCst);
            metadata.size += 1;
        }
        Ok(metadata)
    }
    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        StdFileSystem.create_dir_all(path)
    }
    fn link_new(&self, from: &Path, to: &Path) -> io::Result<()> {
        StdFileSystem.link_new(from, to)
    }
    fn copy_new(&self, from: &Path, to: &Path) -> io::Result<()> {
        StdFileSystem.copy_new(from, to)
    }
    fn write_new(&self, path: &Path, content: &[u8]) -> io::Result<()> {
        StdFileSystem.write_new(path, content)
    }
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        StdFileSystem.read(path)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        StdFileSystem.remove_file(path)
    }
    fn fingerprint(&self, path: &Path) -> io::Result<Fingerprint> {
        StdFileSystem.fingerprint(path)
    }
}

/// Reçoit `facture.pdf` en lisant son disque réel, puis le traite avec `fs`.
fn process_with(fs: ChangingFile) -> (Fixture, DocumentId, Processing) {
    let f = fixture_with(Arc::new(fs));
    f.workflows
        .create(invoices(&f.dir.path().join("Comptabilité"), true))
        .unwrap();
    let file = write(f.dir.path(), "facture.pdf", "contenu");
    // La réception lit aussi les propriétés : elle consomme une modification.
    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());
    let outcome = f.ingestion.process(id).unwrap();
    (f, id, outcome)
}

#[test]
fn starts_over_once_when_the_file_changes_before_the_action() {
    let (f, id, outcome) = process_with(ChangingFile::new(2));

    assert!(
        matches!(outcome, Processing::Processed { .. }),
        "{outcome:?}"
    );
    assert_eq!(
        f.logs.for_document(id).unwrap().len(),
        1,
        "le premier essai, arrêté avant toute action, n'est pas au journal"
    );
}

#[test]
fn waits_when_the_file_keeps_changing() {
    let (f, id, outcome) = process_with(ChangingFile::new(3));

    assert_eq!(
        outcome,
        Processing::Waiting(WaitingReason::ChangedDuringProcessing)
    );
    assert_eq!(f.logs.for_document(id).unwrap(), []);
    assert_eq!(
        f.documents.get(id).unwrap().unwrap().status,
        DocumentStatus::Waiting
    );
}

#[test]
fn ignores_a_document_without_touching_the_file() {
    let f = fixture();
    let file = write(f.dir.path(), "courrier.pdf", "contenu");
    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());
    f.ingestion.process(id).unwrap();
    assert_eq!(f.waiting_zone.list().unwrap().len(), 1);

    f.ingestion.ignore(id).unwrap();

    assert_eq!(f.waiting_zone.list().unwrap(), []);
    assert_eq!(
        f.documents.get(id).unwrap().unwrap().status,
        DocumentStatus::Ignored
    );
    assert!(file.is_file(), "le fichier de l'utilisateur est intact");
    assert!(matches!(
        f.ingestion.ignore(id),
        Err(IngestionError::NotProcessable(DocumentStatus::Ignored))
    ));
}

#[test]
fn keeps_an_encrypted_copy_while_the_document_waits() {
    let f = fixture();
    let file = write(f.dir.path(), "courrier.pdf", "contenu");
    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());

    f.ingestion.process(id).unwrap();
    // La copie survit à la disparition de l'original.
    fs::remove_file(&file).unwrap();
    assert_eq!(f.copies.read(id).unwrap(), b"contenu");

    f.ingestion.ignore(id).unwrap();
    assert_eq!(
        f.copies.stored().unwrap(),
        [],
        "la copie part avec l'entrée"
    );
}

#[test]
fn removes_the_copy_when_the_document_is_processed_again() {
    let f = fixture();
    let file = write(f.dir.path(), "courrier.pdf", "contenu");
    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());
    f.ingestion.process(id).unwrap();
    assert_eq!(f.copies.stored().unwrap(), [id]);

    f.ingestion.process(id).unwrap();

    // Toujours sans correspondance : nouvelle entrée, nouvelle copie.
    assert_eq!(f.copies.stored().unwrap(), [id]);
    f.workflows
        .create(invoices(&f.dir.path().join("Courriers"), true))
        .unwrap();
    let renamed = write(f.dir.path(), "facture-courrier.pdf", "autre contenu");
    let other = accepted(
        f.ingestion
            .receive(&renamed, DocumentOrigin::Manual)
            .unwrap(),
    );
    f.ingestion.process(other).unwrap();
    assert_eq!(
        f.copies.stored().unwrap(),
        [id],
        "un document traité n'a pas de copie"
    );
}

#[test]
fn purges_copies_left_without_a_waiting_entry() {
    let f = fixture();
    let file = write(f.dir.path(), "courrier.pdf", "contenu");
    let waiting = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());
    f.ingestion.process(waiting).unwrap();
    let orphan = samples::document_id(999);
    f.copies.store(orphan, &file).unwrap();

    assert_eq!(f.ingestion.purge_orphan_copies().unwrap(), 1);

    assert_eq!(f.copies.stored().unwrap(), [waiting]);
}

#[test]
fn explains_why_each_document_waits() {
    let f = fixture();
    let archive = f.dir.path().join("Comptabilité");
    let invoices_workflow = f.workflows.create(invoices(&archive, true)).unwrap();
    // Aucune correspondance.
    let letter = write(f.dir.path(), "courrier.pdf", "courrier");
    let letter = accepted(
        f.ingestion
            .receive(&letter, DocumentOrigin::Manual)
            .unwrap(),
    );
    f.ingestion.process(letter).unwrap();
    // Déjà traité.
    let first = write(f.dir.path(), "facture.pdf", "facture");
    let first = accepted(f.ingestion.receive(&first, DocumentOrigin::Manual).unwrap());
    f.ingestion.process(first).unwrap();
    let again = write(f.dir.path(), "facture (2).pdf", "facture");
    f.ingestion.receive(&again, DocumentOrigin::Manual).unwrap();

    let items = f.ingestion.waiting().unwrap();

    assert_eq!(items.len(), 2);
    assert_eq!(items[0].document.id, letter);
    assert_eq!(items[0].reason, WaitingReason::NoMatch);
    assert!(items[0].file_present);
    assert_eq!(items[0].failure, None);
    assert_eq!(
        items[1].original,
        Some(OriginalProcessing {
            workflow_id: invoices_workflow.id,
            processed_at: samples::date(0),
        })
    );
}

#[test]
fn explains_which_action_failed() {
    let f = fixture();
    f.workflows
        .create(invoices(&f.dir.path().join("Absent"), false))
        .unwrap();
    let file = write(f.dir.path(), "facture.pdf", "contenu");
    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());
    f.ingestion.process(id).unwrap();

    let items = f.ingestion.waiting().unwrap();

    assert_eq!(
        items[0].failure,
        Some(WaitingFailure {
            action: Some(crate::action::ActionKind::Move),
            error: Some("destination_missing".to_owned()),
        })
    );
}

#[test]
fn applies_the_workflow_chosen_by_the_user() {
    let f = fixture();
    let archive = f.dir.path().join("Comptabilité");
    let workflow = f.workflows.create(invoices(&archive, true)).unwrap();
    // Son nom ne contient pas « facture » : le déclencheur ne le reconnaît pas.
    let file = write(f.dir.path(), "scan-0042.pdf", "contenu");
    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());
    f.ingestion.process(id).unwrap();

    let outcome = f.ingestion.apply_workflow(id, workflow.id).unwrap();

    assert!(
        matches!(outcome, Processing::Processed { .. }),
        "{outcome:?}"
    );
    assert!(archive.join("scan-0042.pdf").is_file());
    assert_eq!(f.waiting_zone.list().unwrap(), []);
    assert_eq!(f.copies.stored().unwrap(), []);
    assert!(matches!(
        f.ingestion.apply_workflow(id, workflow.id),
        Err(IngestionError::NotProcessable(DocumentStatus::Processed))
    ));
}

#[test]
fn refuses_an_unknown_workflow_without_touching_the_document() {
    let f = fixture();
    let file = write(f.dir.path(), "courrier.pdf", "contenu");
    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());
    f.ingestion.process(id).unwrap();

    assert!(matches!(
        f.ingestion.apply_workflow(id, samples::workflow_id(999)),
        Err(IngestionError::UnknownWorkflow)
    ));
    assert_eq!(f.waiting_zone.list().unwrap().len(), 1);
}

#[test]
fn keeps_a_waiting_document_whose_file_is_gone() {
    let f = fixture();
    let workflow = f
        .workflows
        .create(invoices(&f.dir.path().join("Comptabilité"), true))
        .unwrap();
    let file = write(f.dir.path(), "courrier.pdf", "contenu");
    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());
    f.ingestion.process(id).unwrap();
    fs::remove_file(&file).unwrap();

    assert_eq!(
        f.ingestion.apply_workflow(id, workflow.id).unwrap(),
        Processing::Missing
    );
    assert_eq!(f.ingestion.process(id).unwrap(), Processing::Missing);

    let items = f.ingestion.waiting().unwrap();
    assert_eq!(items.len(), 1);
    assert!(!items[0].file_present);
    assert_eq!(f.copies.stored().unwrap(), [id], "la copie reste");
}

#[test]
fn previews_the_first_page_from_the_encrypted_copy() {
    let f = fixture();
    let file = write(f.dir.path(), "courrier.pdf", "contenu");
    let id = accepted(f.ingestion.receive(&file, DocumentOrigin::Manual).unwrap());
    f.ingestion.process(id).unwrap();
    fs::remove_file(&file).unwrap();

    let preview = f.ingestion.preview(id).unwrap().unwrap();

    assert_eq!(preview.mime, "image/png");
    assert_eq!(
        preview.data, b"image-1-60",
        "seule la première page est rendue"
    );
}

#[test]
fn previews_an_image_as_is_and_nothing_for_other_formats() {
    let f = fixture();
    let image = write(f.dir.path(), "photo.jpg", "jpeg");
    let image = accepted(f.ingestion.receive(&image, DocumentOrigin::Manual).unwrap());
    let sheet = write(f.dir.path(), "tableau.xlsx", "xlsx");
    let sheet = accepted(f.ingestion.receive(&sheet, DocumentOrigin::Manual).unwrap());

    let preview = f.ingestion.preview(image).unwrap().unwrap();

    assert_eq!(preview.mime, "image/jpeg");
    assert_eq!(preview.data, b"jpeg", "lu dans le fichier, faute de copie");
    assert_eq!(f.ingestion.preview(sheet).unwrap(), None);
}
