//! File de traitement des documents reçus : chaque lot (fichiers déposés,
//! reprise au démarrage) passe par l'[`IngestionService`] de `minim-core`,
//! sur un fil dédié, hors du fil de l'interface.
//!
//! Les documents sont traités un par un, dans l'ordre du lot : un seul
//! processus PDFium (D-39), et pas de course entre deux documents qui
//! viseraient le même nom de fichier. L'interface suit l'avancement par des
//! événements, sans chemin complet ni contenu.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use minim_core::{
    DocumentId, DocumentOrigin, IngestionError, IngestionService, Processing, Reception,
    WaitingReason,
};
use serde::Serialize;

/// Événement émis pour chaque fichier d'un lot.
pub const INGESTION_PROGRESS: &str = "ingestion_progress";
/// Événement émis à la fin d'un lot.
pub const INGESTION_FINISHED: &str = "ingestion_finished";

/// Limites d'un lot. Les valeurs par défaut conviennent aux usages visés ;
/// elles deviendront réglables avec les paramètres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IngestionLimits {
    /// Taille maximale d'un fichier, en octets.
    pub max_file_bytes: u64,
    /// Nombre maximal de fichiers dans un lot.
    pub max_files: usize,
}

impl Default for IngestionLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 500 * 1024 * 1024,
            max_files: 10_000,
        }
    }
}

/// Ce qu'il est advenu d'un fichier du lot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileOutcome {
    /// Les workflows qui le reconnaissent ont été exécutés.
    Processed,
    /// Placé en zone d'attente, pour cette raison.
    Waiting {
        /// Raison.
        reason: WaitingReason,
    },
    /// Le même contenu est déjà en cours de traitement (D-39).
    AlreadyInProgress,
    /// Format pas encore pris en charge (D-39).
    Unsupported {
        /// Extension, en minuscules, si le nom en a une.
        #[cfg_attr(test, ts(optional))]
        #[serde(skip_serializing_if = "Option::is_none")]
        extension: Option<String>,
    },
    /// Fichier plus gros que la limite.
    TooLarge,
    /// Fichier introuvable.
    Missing,
    /// Lot annulé avant le traitement de ce fichier.
    Cancelled,
    /// Erreur inattendue ; le détail n'est que dans les logs.
    Failed,
}

impl From<Processing> for FileOutcome {
    fn from(processing: Processing) -> Self {
        match processing {
            Processing::Processed { .. } => Self::Processed,
            Processing::Waiting(reason) => Self::Waiting { reason },
            Processing::Missing => Self::Missing,
        }
    }
}

/// Avancement d'un lot, après chaque fichier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct IngestionProgress {
    /// Lot concerné.
    #[cfg_attr(test, ts(type = "number"))]
    pub batch: u64,
    /// Fichiers terminés, celui-ci compris.
    pub done: usize,
    /// Fichiers du lot.
    pub total: usize,
    /// Nom du fichier (sans dossier).
    pub name: String,
    /// Ce qu'il est advenu du fichier.
    pub outcome: FileOutcome,
}

/// Résumé d'un lot terminé.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct IngestionSummary {
    /// Lot concerné.
    #[cfg_attr(test, ts(type = "number"))]
    pub batch: u64,
    /// Fichiers du lot.
    pub total: usize,
    /// Fichiers traités par un workflow.
    pub processed: usize,
    /// Fichiers placés en zone d'attente.
    pub waiting: usize,
    /// Doublons de fichiers encore en cours.
    pub already_in_progress: usize,
    /// Fichiers d'un format non pris en charge.
    pub unsupported: usize,
    /// Extensions non prises en charge rencontrées, triées.
    pub unsupported_extensions: Vec<String>,
    /// Fichiers trop gros.
    pub too_large: usize,
    /// Fichiers introuvables.
    pub missing: usize,
    /// Fichiers non traités parce que le lot a été annulé.
    pub cancelled: usize,
    /// Fichiers en erreur inattendue.
    pub failed: usize,
    /// Fichiers des dossiers déposés au-delà de la limite du lot, non traités.
    pub over_limit: usize,
}

impl IngestionSummary {
    fn count(&mut self, outcome: &FileOutcome) {
        match outcome {
            FileOutcome::Processed => self.processed += 1,
            FileOutcome::Waiting { .. } => self.waiting += 1,
            FileOutcome::AlreadyInProgress => self.already_in_progress += 1,
            FileOutcome::Unsupported { extension } => {
                self.unsupported += 1;
                if let Some(extension) = extension
                    && !self.unsupported_extensions.contains(extension)
                {
                    self.unsupported_extensions.push(extension.clone());
                    self.unsupported_extensions.sort();
                }
            }
            FileOutcome::TooLarge => self.too_large += 1,
            FileOutcome::Missing => self.missing += 1,
            FileOutcome::Cancelled => self.cancelled += 1,
            FileOutcome::Failed => self.failed += 1,
        }
    }
}

/// Événement de la file, transmis à l'interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestionEvent {
    /// Un fichier est terminé.
    Progress(IngestionProgress),
    /// Le lot est terminé.
    Finished(IngestionSummary),
}

/// Destination des événements (l'interface dans l'application).
pub type Emit = Arc<dyn Fn(IngestionEvent) + Send + Sync>;

/// Contenu d'un lot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    /// Fichiers et dossiers déposés par l'utilisateur ; les dossiers sont
    /// parcourus en profondeur.
    Files(Vec<PathBuf>),
    /// Documents déjà reçus, à traiter (reprise au démarrage).
    Documents(Vec<DocumentId>),
}

struct Job {
    batch: u64,
    work: Work,
}

/// File de traitement, partagée par les commandes.
#[derive(Clone)]
pub struct IngestionQueue {
    sender: Sender<Job>,
    cancelled: Arc<Mutex<HashSet<u64>>>,
    next_batch: Arc<AtomicU64>,
    limits: IngestionLimits,
}

impl IngestionQueue {
    /// Démarre le fil de traitement.
    ///
    /// # Erreurs
    ///
    /// Renvoie une erreur si le fil ne peut pas être créé.
    pub fn start(
        service: IngestionService,
        limits: IngestionLimits,
        emit: Emit,
    ) -> std::io::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let cancelled = Arc::new(Mutex::new(HashSet::new()));
        let worker_cancelled = Arc::clone(&cancelled);
        thread::Builder::new()
            .name("minim-ingestion".to_owned())
            .spawn(move || work(&service, limits, &receiver, &worker_cancelled, &emit))?;
        Ok(Self {
            sender,
            cancelled,
            next_batch: Arc::new(AtomicU64::new(1)),
            limits,
        })
    }

    /// Limites appliquées aux lots.
    #[must_use]
    pub const fn limits(&self) -> IngestionLimits {
        self.limits
    }

    /// Ajoute un lot à la file et renvoie son numéro. Les lots sont traités
    /// dans leur ordre d'arrivée.
    ///
    /// # Erreurs
    ///
    /// Renvoie une erreur si le fil de traitement s'est arrêté.
    pub fn submit(&self, work: Work) -> Result<u64, QueueStopped> {
        let batch = self.next_batch.fetch_add(1, Ordering::Relaxed);
        self.sender
            .send(Job { batch, work })
            .map_err(|_| QueueStopped)?;
        Ok(batch)
    }

    /// Annule le lot `batch` : les fichiers pas encore traités sont écartés.
    pub fn cancel(&self, batch: u64) {
        lock(&self.cancelled).insert(batch);
    }
}

/// Le fil de traitement s'est arrêté.
#[derive(Debug, thiserror::Error)]
#[error("file de traitement arrêtée")]
pub struct QueueStopped;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn work(
    service: &IngestionService,
    limits: IngestionLimits,
    receiver: &Receiver<Job>,
    cancelled: &Mutex<HashSet<u64>>,
    emit: &Emit,
) {
    for job in receiver {
        let is_cancelled = || lock(cancelled).contains(&job.batch);
        let summary = run_batch(service, limits, job.batch, job.work, &is_cancelled, emit);
        lock(cancelled).remove(&job.batch);
        tracing::info!(
            batch = summary.batch,
            total = summary.total,
            processed = summary.processed,
            waiting = summary.waiting,
            unsupported = summary.unsupported,
            failed = summary.failed,
            "lot terminé"
        );
        emit(IngestionEvent::Finished(summary));
    }
}

/// Document reçu, en attente de traitement dans ce lot.
struct Received {
    id: DocumentId,
    name: String,
}

/// Traite un lot : reçoit d'abord tous les fichiers (un doublon dans le même
/// lot est ainsi « déjà en cours »), puis traite les documents acceptés.
pub fn run_batch(
    service: &IngestionService,
    limits: IngestionLimits,
    batch: u64,
    work: Work,
    is_cancelled: &dyn Fn() -> bool,
    emit: &Emit,
) -> IngestionSummary {
    let mut summary = IngestionSummary {
        batch,
        ..IngestionSummary::default()
    };
    let mut done = 0;
    let mut report = |summary: &mut IngestionSummary, name: String, outcome: FileOutcome| {
        done += 1;
        summary.count(&outcome);
        emit(IngestionEvent::Progress(IngestionProgress {
            batch,
            done,
            total: summary.total,
            name,
            outcome,
        }));
    };

    let received: Vec<Received> = match work {
        Work::Files(dropped) => {
            let walk::Expanded {
                files: paths,
                over_limit,
            } = walk::expand(&dropped, limits.max_files);
            summary.total = paths.len();
            summary.over_limit = over_limit;
            let mut received = Vec::new();
            for path in paths {
                let name = file_name(&path);
                if is_cancelled() {
                    report(&mut summary, name, FileOutcome::Cancelled);
                    continue;
                }
                match receive(service, limits, &path) {
                    Ok(Some(id)) => received.push(Received { id, name }),
                    Ok(None) => {}
                    Err(outcome) => report(&mut summary, name, outcome),
                }
            }
            received
        }
        Work::Documents(ids) => {
            summary.total = ids.len();
            ids.into_iter()
                .map(|id| Received {
                    id,
                    name: String::new(),
                })
                .collect()
        }
    };

    for document in received {
        let outcome = if is_cancelled() {
            if let Err(error) = service.ignore(document.id) {
                tracing::warn!(%error, "document d'un lot annulé non écarté");
            }
            FileOutcome::Cancelled
        } else {
            match service.process(document.id) {
                Ok(processing) => processing.into(),
                Err(error) => {
                    tracing::warn!(%error, "traitement d'un document impossible");
                    FileOutcome::Failed
                }
            }
        };
        report(&mut summary, document.name, outcome);
    }
    summary
}

/// Reçoit un fichier : `Ok(Some)` s'il est à traiter, `Ok(None)` si sa
/// réception est déjà signalée, `Err` avec ce qu'il en est advenu sinon.
fn receive(
    service: &IngestionService,
    limits: IngestionLimits,
    path: &Path,
) -> Result<Option<DocumentId>, FileOutcome> {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.len() > limits.max_file_bytes => {
            return Err(FileOutcome::TooLarge);
        }
        Ok(_) => {}
        Err(_) => return Err(FileOutcome::Missing),
    }
    match service.receive(path, DocumentOrigin::Manual) {
        Ok(Reception::Accepted(summary)) => Ok(Some(summary.id)),
        Ok(Reception::AlreadyProcessed { original_id, .. }) => Err(FileOutcome::Waiting {
            reason: WaitingReason::AlreadyProcessed { original_id },
        }),
        Ok(Reception::AlreadyInProgress) => Err(FileOutcome::AlreadyInProgress),
        Ok(Reception::Unsupported { extension }) => Err(FileOutcome::Unsupported { extension }),
        Err(IngestionError::File(_) | IngestionError::NotAFile) => Err(FileOutcome::Missing),
        Err(error) => {
            tracing::warn!(%error, "réception d'un fichier impossible");
            Err(FileOutcome::Failed)
        }
    }
}

/// Nom du fichier, sans dossier : seul ce nom est transmis à l'interface.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
mod walk;
