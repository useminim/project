//! Ingestion : le chemin unique de tout document reçu (glisser-déposer, plus
//! tard imprimante), de la réception à l'exécution des workflows ou à la zone
//! d'attente.
//!
//! Le service n'a pas de runtime : il expose des étapes synchrones, que
//! l'application enchaîne et répartit hors du fil de l'interface.
//!
//! 1. [`IngestionService::receive`] : empreinte, format, doublons ; le
//!    document est enregistré en attente de traitement.
//! 2. [`IngestionService::process`] : correspondance des workflows par
//!    priorité (D-10), exécution, journal ; zone d'attente sinon.
//! 3. [`IngestionService::resume_interrupted`] : au démarrage, reprend les
//!    documents restés en cours après un arrêt brutal.
//!
//! Règles de D-39 : un doublon d'un document déjà traité va en zone
//! d'attente ; un format non pris en charge est refusé à l'entrée ; un
//! fichier modifié pendant le traitement est repris une fois, puis va en
//! zone d'attente.
//!
//! En phase 2, les déclencheurs ne portent que sur les propriétés du
//! fichier : le contenu n'est pas lu ici. Sa lecture arrive avec les
//! déclencheurs internes.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::actions::{ExecutionRequest, FailureCode, Tools, run_chain};
use crate::document::{Document, DocumentOrigin, DocumentStatus, DocumentSummary};
use crate::execution::{ActionStatus, ExecutionLog, ExecutionStatus};
use crate::id::{DocumentId, RunId, WorkflowId};
use crate::matching::{FileFacts, MatchDecision, decide};
use crate::ports::{
    Clock, DocumentConverter, DocumentCopies, DocumentKind, DocumentRepository,
    ExecutionLogRepository, FileSystem, IdGenerator, StoreError, WaitingZoneRepository,
    WorkflowRepository,
};
use crate::trial::LocalDate;
use crate::waiting_zone::{WaitingEntry, WaitingReason};
use crate::workflow::Workflow;

/// Nombre de traitements d'un document dont le fichier change pendant
/// l'exécution : un premier essai, puis un nouveau départ (D-39).
const ATTEMPTS: usize = 2;

/// Résultat de la réception d'un fichier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reception {
    /// Document enregistré, à traiter avec [`IngestionService::process`].
    Accepted(DocumentSummary),
    /// Ce contenu a déjà été traité : le document est enregistré et placé en
    /// zone d'attente, sans être traité (D-39).
    AlreadyProcessed {
        /// Le nouveau document, en zone d'attente.
        document: DocumentSummary,
        /// Premier document reçu avec ce contenu.
        original_id: DocumentId,
    },
    /// Ce contenu est déjà reçu et pas encore terminé : rien n'est enregistré
    /// (D-39). Le résumé du lot le compte comme « déjà en cours ».
    AlreadyInProgress,
    /// Format que minim ne sait pas encore traiter : rien n'est enregistré
    /// (D-39). Le résumé du lot l'indique avec son extension.
    Unsupported {
        /// Extension du fichier, sans le point, en minuscules ; absente si le
        /// nom n'en a pas.
        extension: Option<String>,
    },
}

/// Résultat du traitement d'un document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Processing {
    /// Les workflows qui reconnaissent le document ont été exécutés, dans cet
    /// ordre ; chaque exécution est au journal.
    Processed {
        /// Exécutions faites.
        runs: Vec<RunId>,
    },
    /// Le document est en zone d'attente.
    Waiting(WaitingReason),
    /// Le fichier n'est plus à son emplacement : le traitement a échoué. Le
    /// résumé du lot le signale « introuvable ».
    Missing,
}

/// Échec d'une étape de l'ingestion.
#[derive(Debug, thiserror::Error)]
pub enum IngestionError {
    /// Le fichier ne peut pas être lu (absent, droits…).
    #[error("fichier illisible")]
    File(#[source] io::Error),
    /// Le chemin ne désigne pas un fichier (dossier, par exemple).
    #[error("ce chemin ne désigne pas un fichier")]
    NotAFile,
    /// Aucun document ne porte cet identifiant.
    #[error("document inconnu")]
    UnknownDocument,
    /// Aucun workflow ne porte cet identifiant.
    #[error("workflow inconnu")]
    UnknownWorkflow,
    /// Le document n'est pas dans un état qui permet de le traiter.
    #[error("document non traitable dans l'état {0:?}")]
    NotProcessable(DocumentStatus),
    /// Le stockage local a échoué.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Ingestion des documents reçus.
#[derive(Clone)]
pub struct IngestionService {
    documents: Arc<dyn DocumentRepository>,
    waiting_zone: Arc<dyn WaitingZoneRepository>,
    workflows: Arc<dyn WorkflowRepository>,
    logs: Arc<dyn ExecutionLogRepository>,
    copies: Arc<dyn DocumentCopies>,
    fs: Arc<dyn FileSystem>,
    converter: Arc<dyn DocumentConverter>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    local_date: LocalDate,
}

/// Dépôts utilisés par l'ingestion.
#[derive(Clone)]
pub struct IngestionStores {
    /// Documents reçus.
    pub documents: Arc<dyn DocumentRepository>,
    /// Zone d'attente.
    pub waiting_zone: Arc<dyn WaitingZoneRepository>,
    /// Workflows à évaluer.
    pub workflows: Arc<dyn WorkflowRepository>,
    /// Journal des exécutions.
    pub logs: Arc<dyn ExecutionLogRepository>,
    /// Copies chiffrées des documents en zone d'attente (D-40).
    pub copies: Arc<dyn DocumentCopies>,
}

impl IngestionService {
    /// Service d'ingestion : `fs` est le disque sur lequel les actions
    /// agissent (`StdFileSystem` dans l'application).
    #[must_use]
    pub fn new(
        stores: IngestionStores,
        fs: Arc<dyn FileSystem>,
        converter: Arc<dyn DocumentConverter>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        local_date: LocalDate,
    ) -> Self {
        Self {
            documents: stores.documents,
            waiting_zone: stores.waiting_zone,
            workflows: stores.workflows,
            logs: stores.logs,
            copies: stores.copies,
            fs,
            converter,
            clock,
            ids,
            local_date,
        }
    }

    /// Reçoit le fichier `path` : relève son format et son empreinte, repère
    /// un doublon, et l'enregistre en attente de traitement.
    ///
    /// # Erreurs
    ///
    /// [`IngestionError::File`] si le fichier ne peut pas être lu,
    /// [`IngestionError::NotAFile`] pour un dossier,
    /// [`IngestionError::Store`] si le stockage échoue.
    pub fn receive(
        &self,
        path: &Path,
        origin: DocumentOrigin,
    ) -> Result<Reception, IngestionError> {
        let metadata = self.fs.metadata(path).map_err(IngestionError::File)?;
        if !metadata.is_file {
            return Err(IngestionError::NotAFile);
        }
        let original_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let extension = FileFacts::new(original_name.clone(), 0)
            .extension()
            .map(str::to_ascii_lowercase);
        let Some(kind) = extension.as_deref().and_then(DocumentKind::from_extension) else {
            return Ok(Reception::Unsupported { extension });
        };
        let sha256 = self.fs.fingerprint(path).map_err(IngestionError::File)?;

        let previous = self.documents.find_by_hash(&sha256)?;
        if let Some(previous) = &previous
            && !is_finished(previous.status)
        {
            return Ok(Reception::AlreadyInProgress);
        }

        let mut document = Document {
            id: self.ids.document_id(),
            path: path.to_owned(),
            original_name,
            sha256,
            size: metadata.size,
            kind,
            origin,
            received_at: self.clock.now(),
            status: DocumentStatus::Pending,
        };
        match previous {
            Some(previous) if previous.status == DocumentStatus::Processed => {
                document.status = DocumentStatus::Waiting;
                self.documents.save(&document)?;
                self.wait(
                    &document,
                    WaitingReason::AlreadyProcessed {
                        original_id: previous.id,
                    },
                )?;
                Ok(Reception::AlreadyProcessed {
                    document: document.summary(),
                    original_id: previous.id,
                })
            }
            _ => {
                self.documents.save(&document)?;
                Ok(Reception::Accepted(document.summary()))
            }
        }
    }

    /// Traite le document `id` : choisit les workflows qui le reconnaissent,
    /// les exécute et l'inscrit au journal, ou le place en zone d'attente.
    ///
    /// Un document en zone d'attente ou en échec peut être traité à nouveau
    /// (« Traiter quand même », nouvel essai) : son entrée en zone d'attente
    /// est alors retirée.
    ///
    /// # Erreurs
    ///
    /// [`IngestionError::UnknownDocument`] si le document n'existe pas,
    /// [`IngestionError::NotProcessable`] s'il est déjà en cours ou terminé,
    /// [`IngestionError::Store`] si le stockage échoue.
    pub fn process(&self, id: DocumentId) -> Result<Processing, IngestionError> {
        self.run(id, None)
    }

    /// Applique le workflow `workflow_id`, choisi par l'utilisateur, au
    /// document `id` en zone d'attente ou en échec, que son déclencheur le
    /// reconnaisse ou non.
    ///
    /// # Erreurs
    ///
    /// [`IngestionError::UnknownWorkflow`] si le workflow n'existe pas, et les
    /// erreurs de [`IngestionService::process`].
    pub fn apply_workflow(
        &self,
        id: DocumentId,
        workflow_id: WorkflowId,
    ) -> Result<Processing, IngestionError> {
        self.run(id, Some(workflow_id))
    }

    /// Traite le document : par correspondance (`chosen` absent) ou avec le
    /// workflow choisi.
    fn run(
        &self,
        id: DocumentId,
        chosen: Option<WorkflowId>,
    ) -> Result<Processing, IngestionError> {
        let mut document = self
            .documents
            .get(id)?
            .ok_or(IngestionError::UnknownDocument)?;
        if !matches!(
            document.status,
            DocumentStatus::Pending | DocumentStatus::Waiting | DocumentStatus::Failed
        ) {
            return Err(IngestionError::NotProcessable(document.status));
        }
        let workflows = self.workflows.list()?;
        if let Some(chosen) = chosen
            && !workflows.iter().any(|workflow| workflow.id == chosen)
        {
            return Err(IngestionError::UnknownWorkflow);
        }
        // Un document en attente dont le fichier a disparu y reste, avec sa
        // copie chiffrée : l'utilisateur garde la main.
        if document.status == DocumentStatus::Waiting && !self.fs.exists(&document.path) {
            return Ok(Processing::Missing);
        }
        self.leave_waiting_zone(id)?;
        self.set_status(&mut document, DocumentStatus::Processing)?;

        for attempt in 1..=ATTEMPTS {
            let Ok(file) = FileFacts::from_path(&document.path) else {
                self.set_status(&mut document, DocumentStatus::Failed)?;
                return Ok(Processing::Missing);
            };
            let selected = match chosen {
                Some(chosen) => vec![chosen],
                None => match decide(&workflows, &file).decision {
                    MatchDecision::WaitingZone { reason } => {
                        return self.send_to_waiting_zone(&mut document, reason);
                    }
                    MatchDecision::Execute { workflows: ids } => ids,
                },
            };
            let chain: Vec<&Workflow> = selected
                .iter()
                .filter_map(|id| workflows.iter().find(|workflow| workflow.id == *id))
                .collect();

            let now = self.clock.now();
            let request = ExecutionRequest {
                document_id: document.id,
                location: &document.path,
                file: &file,
                file_date: file.modified_at().map(|date| (self.local_date)(date)),
                today: (self.local_date)(now),
                started_at: now,
            };
            let tools = Tools {
                fs: self.fs.as_ref(),
                converter: self.converter.as_ref(),
            };
            let run = run_chain(tools, &chain, self.ids.as_ref(), &request);
            let failure = run.runs.last().and_then(|last| {
                last.failure
                    .map(|code| (code, last.log.workflow_id, last.log.id))
            });

            // Fichier modifié avant la première action : rien n'a été fait,
            // on recommence une fois depuis l'analyse (D-39).
            if let Some((FailureCode::FileChanged, _, _)) = failure
                && run.runs.len() == 1
            {
                if attempt < ATTEMPTS {
                    continue;
                }
                return self
                    .send_to_waiting_zone(&mut document, WaitingReason::ChangedDuringProcessing);
            }

            for workflow_run in &run.runs {
                self.logs.append(&workflow_run.log)?;
            }
            document.path = run.location;
            return match failure {
                Some((FailureCode::SourceMissing, _, _)) if run.runs.len() == 1 => {
                    self.set_status(&mut document, DocumentStatus::Failed)?;
                    Ok(Processing::Missing)
                }
                Some((_, workflow_id, run_id)) => self.send_to_waiting_zone(
                    &mut document,
                    WaitingReason::ActionFailed {
                        workflow_id,
                        run_id,
                    },
                ),
                None => {
                    self.set_status(&mut document, DocumentStatus::Processed)?;
                    Ok(Processing::Processed {
                        runs: run
                            .runs
                            .iter()
                            .map(|workflow_run| workflow_run.log.id)
                            .collect(),
                    })
                }
            };
        }
        self.send_to_waiting_zone(&mut document, WaitingReason::ChangedDuringProcessing)
    }

    /// Au démarrage : reprend les documents restés en cours après un arrêt
    /// brutal, et renvoie tous ceux qui attendent d'être traités (repris, ou
    /// reçus mais pas encore traités), du plus ancien au plus récent.
    ///
    /// Une action déjà inscrite au journal n'est jamais refaite : un document
    /// dont une exécution a réussi est considéré comme traité, à
    /// l'emplacement que donne son journal.
    ///
    /// # Erreurs
    ///
    /// [`IngestionError::Store`] si le stockage échoue.
    pub fn resume_interrupted(&self) -> Result<Vec<DocumentId>, IngestionError> {
        for mut document in self.documents.list_by_status(DocumentStatus::Processing)? {
            let logs = self.logs.for_document(document.id)?;
            let succeeded: Vec<&ExecutionLog> = logs
                .iter()
                .filter(|log| log.status == ExecutionStatus::Success)
                .collect();
            if succeeded.is_empty() {
                self.set_status(&mut document, DocumentStatus::Pending)?;
            } else {
                if let Some(location) = final_location(&succeeded) {
                    document.path = location;
                }
                self.set_status(&mut document, DocumentStatus::Processed)?;
            }
        }
        Ok(self
            .documents
            .list_by_status(DocumentStatus::Pending)?
            .into_iter()
            .map(|document| document.id)
            .collect())
    }

    /// Écarte le document `id` : minim ne le traite plus, et il quitte la zone
    /// d'attente. Le fichier de l'utilisateur n'est pas touché (D-39). Sert à
    /// « Retirer de la liste » et à l'annulation d'un lot.
    ///
    /// # Erreurs
    ///
    /// [`IngestionError::UnknownDocument`] si le document n'existe pas,
    /// [`IngestionError::NotProcessable`] s'il est en cours ou déjà traité,
    /// [`IngestionError::Store`] si le stockage échoue.
    pub fn ignore(&self, id: DocumentId) -> Result<(), IngestionError> {
        let mut document = self
            .documents
            .get(id)?
            .ok_or(IngestionError::UnknownDocument)?;
        if !document.status.can_become(DocumentStatus::Ignored) {
            return Err(IngestionError::NotProcessable(document.status));
        }
        self.leave_waiting_zone(id)?;
        self.set_status(&mut document, DocumentStatus::Ignored)
    }

    /// Au démarrage : supprime les copies chiffrées qui n'ont plus d'entrée en
    /// zone d'attente (arrêt brutal, base mise de côté), et renvoie leur
    /// nombre.
    ///
    /// # Erreurs
    ///
    /// [`IngestionError::Store`] si la zone d'attente ne peut pas être lue,
    /// [`IngestionError::File`] si les copies ne peuvent pas être listées.
    pub fn purge_orphan_copies(&self) -> Result<usize, IngestionError> {
        let waiting: Vec<DocumentId> = self
            .waiting_zone
            .list()?
            .into_iter()
            .map(|entry| entry.document_id)
            .collect();
        let mut removed = 0;
        for id in self.copies.stored().map_err(IngestionError::File)? {
            if !waiting.contains(&id) && self.copies.remove(id).map_err(IngestionError::File)? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    fn send_to_waiting_zone(
        &self,
        document: &mut Document,
        reason: WaitingReason,
    ) -> Result<Processing, IngestionError> {
        self.set_status(document, DocumentStatus::Waiting)?;
        self.wait(document, reason.clone())?;
        Ok(Processing::Waiting(reason))
    }

    /// Place le document en zone d'attente et garde sa copie chiffrée
    /// (D-40). Une copie impossible (disque plein) n'empêche pas l'attente :
    /// l'original est encore à sa place.
    fn wait(&self, document: &Document, reason: WaitingReason) -> Result<(), IngestionError> {
        self.waiting_zone.put(&WaitingEntry {
            document_id: document.id,
            reason,
            entered_at: self.clock.now(),
        })?;
        if let Err(error) = self.copies.store(document.id, &document.path) {
            tracing::warn!(document = %document.id, kind = ?error.kind(), "copie chiffrée impossible");
        }
        Ok(())
    }

    /// Retire le document de la zone d'attente, avec sa copie chiffrée.
    fn leave_waiting_zone(&self, id: DocumentId) -> Result<(), IngestionError> {
        self.waiting_zone.remove(id)?;
        if let Err(error) = self.copies.remove(id) {
            tracing::warn!(document = %id, kind = ?error.kind(), "copie chiffrée non supprimée");
        }
        Ok(())
    }

    /// Change le statut et enregistre le document (emplacement compris).
    fn set_status(
        &self,
        document: &mut Document,
        status: DocumentStatus,
    ) -> Result<(), IngestionError> {
        document
            .transition(status)
            .map_err(|error| StoreError::InvalidTransition {
                id: document.id.to_string(),
                from: error.from,
                to: error.to,
            })?;
        self.documents.save(document)?;
        Ok(())
    }
}

/// Un document dans cet état a fini son passage dans le pipeline : un
/// nouveau document au même contenu est un vrai doublon.
const fn is_finished(status: DocumentStatus) -> bool {
    matches!(
        status,
        DocumentStatus::Processed | DocumentStatus::Failed | DocumentStatus::Ignored
    )
}

/// Emplacement du fichier après les exécutions réussies : la destination de
/// la dernière opération qui l'a déplacé ou renommé.
fn final_location(logs: &[&ExecutionLog]) -> Option<PathBuf> {
    logs.iter()
        .flat_map(|log| &log.actions)
        .filter(|action| action.status == ActionStatus::Success)
        .flat_map(|action| &action.operations)
        .rfind(|operation| !operation.kind.creates_a_file())
        .map(|operation| operation.to.clone())
}

#[cfg(test)]
mod tests;
mod waiting;

pub use waiting::{OriginalProcessing, Preview, WaitingFailure, WaitingItem};
