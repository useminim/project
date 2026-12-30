//! Historique des exécutions et annulation (D-10) : une exécution réussie
//! s'annule à partir de son journal, opération par opération, en ordre
//! inverse.
//!
//! Tout est vérifié avant de toucher au disque : chaque fichier produit doit
//! être à sa place et inchangé (même empreinte), et chaque emplacement
//! d'origine libre. Si une seule condition manque, rien n'est défait et la
//! raison est renvoyée à l'utilisateur.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;

use jiff::{SignedDuration, Timestamp};

use crate::action::ActionKind;
use crate::actions::undo;
use crate::execution::{ActionStatus, ExecutionLog, ExecutionStatus, FileOperation, Fingerprint};
use crate::id::{RunId, WorkflowId};
use crate::ports::{
    Clock, DocumentRepository, ExecutionLogQuery, ExecutionLogRepository, FileSystem,
    SettingsRepository, StoreError,
};

/// Clé du réglage de la durée de conservation du journal, en jours.
const RETENTION_KEY: &str = "history.retention_days";
/// Durée de conservation par défaut du journal, en jours.
pub const DEFAULT_RETENTION_DAYS: u32 = 90;
/// Durée de conservation la plus longue acceptée, en jours (10 ans).
pub const MAX_RETENTION_DAYS: u32 = 3650;

/// Exécution telle que l'historique l'affiche : sans aucun chemin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct HistoryEntry {
    /// Identifiant de l'exécution.
    pub id: RunId,
    /// Nom actuel du fichier traité ; absent pour un essai depuis le wizard.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document_name: Option<String>,
    /// Workflow exécuté.
    pub workflow_id: WorkflowId,
    /// Résultat.
    pub status: ExecutionStatus,
    /// Début.
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub started_at: Timestamp,
    /// Annulation, si l'exécution a été annulée.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub undone_at: Option<Timestamp>,
    /// Code de l'échec (`FailureCode`), si une action a échoué.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Actions, dans l'ordre.
    pub actions: Vec<HistoryAction>,
    /// L'exécution a réussi et a modifié des fichiers : elle peut être
    /// annulée, si les fichiers n'ont pas changé depuis.
    pub undoable: bool,
}

/// Action d'une exécution, dans l'historique.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct HistoryAction {
    /// Type d'action.
    pub kind: ActionKind,
    /// Résultat.
    pub status: ActionStatus,
    /// Durée, en millisecondes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub duration_ms: u64,
    /// Nombre de fichiers créés, déplacés ou renommés.
    pub files: usize,
}

/// Durée de conservation refusée.
#[derive(Debug, thiserror::Error)]
pub enum RetentionError {
    /// Hors de 1 jour à [`MAX_RETENTION_DAYS`].
    #[error("durée de conservation hors limites")]
    OutOfRange,
    /// Le stockage local a échoué.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Pourquoi une exécution ne peut pas être annulée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum UndoRefusal {
    /// Un fichier produit par l'exécution a été modifié depuis.
    ProducedFileChanged,
    /// Un fichier produit par l'exécution n'est plus à sa place.
    ProducedFileMissing,
    /// Un fichier occupe déjà l'emplacement d'origine.
    OriginalLocationTaken,
    /// L'exécution n'a rien modifié sur le disque.
    NothingToUndo,
    /// L'exécution n'a pas réussi, ou a déjà été annulée.
    NotUndoable,
}

/// Échec d'une annulation.
#[derive(Debug, thiserror::Error)]
pub enum UndoError {
    /// Aucune exécution ne porte cet identifiant.
    #[error("exécution inconnue")]
    UnknownRun,
    /// L'annulation n'est pas possible sans risque ; rien n'a été défait.
    #[error("annulation refusée : {0:?}")]
    Refused(UndoRefusal),
    /// Lecture ou écriture impossible pendant l'annulation.
    #[error("annulation interrompue")]
    File(#[source] io::Error),
    /// Le stockage local a échoué.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Historique des exécutions.
#[derive(Clone)]
pub struct HistoryService {
    logs: Arc<dyn ExecutionLogRepository>,
    documents: Arc<dyn DocumentRepository>,
    settings: Arc<dyn SettingsRepository>,
    fs: Arc<dyn FileSystem>,
    clock: Arc<dyn Clock>,
}

impl HistoryService {
    /// Service d'historique : `fs` est le disque sur lequel l'annulation
    /// agit (`StdFileSystem` dans l'application).
    #[must_use]
    pub fn new(
        logs: Arc<dyn ExecutionLogRepository>,
        documents: Arc<dyn DocumentRepository>,
        settings: Arc<dyn SettingsRepository>,
        fs: Arc<dyn FileSystem>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            logs,
            documents,
            settings,
            fs,
            clock,
        }
    }

    /// Exécutions qui répondent à `query`, de la plus récente à la plus
    /// ancienne, sans aucun chemin.
    ///
    /// # Erreurs
    ///
    /// Renvoie une erreur si le stockage échoue.
    pub fn search(&self, query: &ExecutionLogQuery) -> Result<Vec<HistoryEntry>, StoreError> {
        self.logs
            .search(query)?
            .into_iter()
            .map(|log| self.entry(log))
            .collect()
    }

    fn entry(&self, log: ExecutionLog) -> Result<HistoryEntry, StoreError> {
        let document_name = self
            .documents
            .get(log.document_id)?
            .map(|document| document.file_name());
        let undoable = log.status == ExecutionStatus::Success
            && log.actions.iter().any(|action| {
                action.status == ActionStatus::Success && !action.operations.is_empty()
            });
        Ok(HistoryEntry {
            id: log.id,
            document_name,
            workflow_id: log.workflow_id,
            status: log.status,
            started_at: log.started_at,
            undone_at: log.undone_at,
            error: log.error,
            actions: log
                .actions
                .into_iter()
                .map(|action| HistoryAction {
                    kind: action.kind,
                    status: action.status,
                    duration_ms: action.duration_ms,
                    files: action.operations.len(),
                })
                .collect(),
            undoable,
        })
    }

    /// Durée de conservation du journal, en jours (90 par défaut).
    ///
    /// # Erreurs
    ///
    /// Renvoie une erreur si le stockage échoue.
    pub fn retention_days(&self) -> Result<u32, StoreError> {
        Ok(self
            .settings
            .get(RETENTION_KEY)?
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|days| (1..=MAX_RETENTION_DAYS).contains(days))
            .unwrap_or(DEFAULT_RETENTION_DAYS))
    }

    /// Change la durée de conservation du journal, en jours.
    ///
    /// # Erreurs
    ///
    /// [`RetentionError::OutOfRange`] hors de 1 à [`MAX_RETENTION_DAYS`],
    /// [`RetentionError::Store`] si le stockage échoue.
    pub fn set_retention_days(&self, days: u32) -> Result<(), RetentionError> {
        if !(1..=MAX_RETENTION_DAYS).contains(&days) {
            return Err(RetentionError::OutOfRange);
        }
        self.settings.set(RETENTION_KEY, &days.to_string())?;
        Ok(())
    }

    /// Supprime du journal les exécutions plus anciennes que la durée de
    /// conservation, et renvoie leur nombre. Appelée au démarrage.
    ///
    /// # Erreurs
    ///
    /// Renvoie une erreur si le stockage échoue.
    pub fn purge(&self) -> Result<usize, StoreError> {
        let days = i64::from(self.retention_days()?);
        let cutoff = self.clock.now() - SignedDuration::from_hours(24 * days);
        self.logs.purge_before(cutoff)
    }

    /// Annule l'exécution `id` : les fichiers reviennent à leur état d'avant,
    /// et l'exécution est marquée annulée. Le document reprend son
    /// emplacement d'origine.
    ///
    /// # Erreurs
    ///
    /// [`UndoError::UnknownRun`] si l'exécution n'existe pas,
    /// [`UndoError::Refused`] si l'annulation n'est pas sûre (rien n'est alors
    /// défait), [`UndoError::File`] si le disque échoue en cours de route,
    /// [`UndoError::Store`] si le stockage échoue.
    pub fn undo(&self, id: RunId) -> Result<(), UndoError> {
        let log = self.logs.get(id)?.ok_or(UndoError::UnknownRun)?;
        if log.status != ExecutionStatus::Success {
            return Err(UndoError::Refused(UndoRefusal::NotUndoable));
        }
        let operations: Vec<&FileOperation> = log
            .actions
            .iter()
            .filter(|action| action.status == ActionStatus::Success)
            .flat_map(|action| &action.operations)
            .collect();
        if operations.is_empty() {
            return Err(UndoError::Refused(UndoRefusal::NothingToUndo));
        }
        self.check(&operations)?;

        for operation in operations.iter().rev() {
            undo(self.fs.as_ref(), operation).map_err(UndoError::File)?;
        }
        if !self.logs.mark_undone(id, self.clock.now())? {
            // Annulée entre-temps par un autre appel : les fichiers sont
            // revenus, il n'y a rien de plus à faire.
            return Ok(());
        }
        // Le document revient là où il était avant la première opération qui
        // l'a déplacé ou renommé.
        let original = operations
            .iter()
            .find(|operation| !operation.kind.creates_a_file())
            .map(|operation| operation.from.clone());
        if let Some(original) = original
            && let Some(mut document) = self.documents.get(log.document_id)?
        {
            document.path = original;
            self.documents.save(&document)?;
        }
        Ok(())
    }

    /// Vérifie, sans rien modifier, que chaque opération peut être défaite
    /// dans l'ordre inverse. Les effets des opérations déjà vérifiées sont
    /// suivis dans `simulated` : un fichier renommé puis déplacé n'existe plus
    /// à son nom intermédiaire.
    fn check(&self, operations: &[&FileOperation]) -> Result<(), UndoError> {
        let mut simulated: HashMap<PathBuf, Option<Fingerprint>> = HashMap::new();
        for operation in operations.iter().rev() {
            match self.state(&simulated, &operation.to)? {
                None => return Err(UndoError::Refused(UndoRefusal::ProducedFileMissing)),
                Some(fingerprint) if fingerprint != operation.fingerprint => {
                    return Err(UndoError::Refused(UndoRefusal::ProducedFileChanged));
                }
                Some(_) => {}
            }
            simulated.insert(operation.to.clone(), None);
            if !operation.kind.creates_a_file() {
                // Un changement de casse seule désigne le même fichier sur
                // Windows et macOS : l'origine n'est pas « occupée ».
                if !same_file_other_case(&operation.from, &operation.to)
                    && self.state(&simulated, &operation.from)?.is_some()
                {
                    return Err(UndoError::Refused(UndoRefusal::OriginalLocationTaken));
                }
                simulated.insert(operation.from.clone(), Some(operation.fingerprint));
            }
        }
        Ok(())
    }

    /// Empreinte du fichier à `path` (absent : `None`), en tenant compte des
    /// opérations déjà simulées.
    fn state(
        &self,
        simulated: &HashMap<PathBuf, Option<Fingerprint>>,
        path: &Path,
    ) -> Result<Option<Fingerprint>, UndoError> {
        if let Some(state) = simulated.get(path) {
            return Ok(*state);
        }
        if !self.fs.exists(path) {
            return Ok(None);
        }
        self.fs.fingerprint(path).map(Some).map_err(UndoError::File)
    }
}

/// `from` et `to` ne diffèrent que par la casse du nom, dans le même dossier.
fn same_file_other_case(from: &Path, to: &Path) -> bool {
    from != to
        && from.parent() == to.parent()
        && from.file_name().zip(to.file_name()).is_some_and(|(a, b)| {
            a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        })
}

#[cfg(test)]
mod tests;
