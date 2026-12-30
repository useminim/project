//! Journal d'exécution : la trace locale du passage d'un document dans un
//! workflow.

use std::fmt;
use std::path::PathBuf;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::action::ActionKind;
use crate::id::{DocumentId, RunId, WorkflowId};

pub use crate::fingerprint::{Fingerprint, FingerprintError};

/// Entrée du journal pour une exécution de workflow sur un document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct ExecutionLog {
    /// Identifiant de l'exécution.
    pub id: RunId,
    /// Document traité.
    pub document_id: DocumentId,
    /// Workflow exécuté.
    pub workflow_id: WorkflowId,
    /// Version du workflow au moment de l'exécution.
    pub workflow_version: u32,
    /// Résultat global.
    pub status: ExecutionStatus,
    /// Actions exécutées, dans l'ordre.
    pub actions: Vec<ActionRecord>,
    /// Message d'erreur si l'exécution a échoué.
    pub error: Option<String>,
    /// Début de l'exécution.
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub started_at: Timestamp,
    /// Annulation de l'exécution depuis l'historique, si elle a été annulée.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub undone_at: Option<Timestamp>,
}

/// Résultat global d'une exécution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStatus {
    /// Toutes les actions ont réussi.
    Success,
    /// Une action a échoué.
    Failed,
    /// Le document a été placé en zone d'attente.
    SentToWaitingZone,
    /// L'exécution avait réussi, puis a été annulée depuis l'historique :
    /// les fichiers sont revenus à leur état d'avant.
    Undone,
}

/// Trace d'une action au sein d'une exécution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ActionRecord {
    /// Type de l'action.
    #[serde(rename = "type")]
    pub kind: ActionKind,
    /// Résultat de l'action.
    pub status: ActionStatus,
    /// Durée de l'action en millisecondes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub duration_ms: u64,
    /// Opérations faites sur le disque, dans l'ordre, de quoi les annuler
    /// plus tard : une seule pour un renommage, un déplacement ou une copie,
    /// une par fichier produit pour une conversion. Vide si l'action n'a rien
    /// changé (renommage vers le même nom, par exemple).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(as = "Option<Vec<FileOperation>>", optional))]
    pub operations: Vec<FileOperation>,
}

/// Nature d'une opération sur un fichier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    /// Le fichier a changé de nom dans son dossier.
    Rename,
    /// Le fichier a changé de dossier.
    Move,
    /// Une copie du fichier a été créée ; l'original n'a pas bougé.
    Copy,
    /// Un fichier converti a été créé à partir du fichier ; l'original n'a
    /// pas bougé.
    Convert,
}

impl OperationKind {
    /// L'opération a créé un nouveau fichier et laissé l'original en place :
    /// l'annuler revient à supprimer le fichier produit.
    #[must_use]
    pub const fn creates_a_file(self) -> bool {
        matches!(self, Self::Copy | Self::Convert)
    }
}

/// Opération faite sur un fichier, enregistrée dans le journal chiffré pour
/// pouvoir l'annuler. `Debug` n'affiche pas les chemins.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FileOperation {
    /// Nature de l'opération.
    pub kind: OperationKind,
    /// Emplacement d'origine (pour une copie ou une conversion : le fichier
    /// de départ).
    pub from: PathBuf,
    /// Emplacement produit.
    pub to: PathBuf,
    /// Empreinte du fichier produit : l'annulation vérifie qu'il n'a pas
    /// changé depuis.
    pub fingerprint: Fingerprint,
}

impl fmt::Debug for FileOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileOperation")
            .field("kind", &self.kind)
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

/// Résultat d'une action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ActionStatus {
    /// L'action a réussi.
    Success,
    /// L'action a échoué.
    Failed,
    /// L'action avait réussi, puis a été annulée parce qu'une action suivante
    /// du workflow a échoué (D-10).
    RolledBack,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_the_documented_example() {
        let value: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/execution_log.json")).unwrap();
        let log: ExecutionLog = serde_json::from_value(value.clone()).unwrap();

        assert_eq!(log.status, ExecutionStatus::Success);
        assert_eq!(log.actions[0].kind, ActionKind::Rename);
        assert_eq!(serde_json::to_value(&log).unwrap(), value);
    }

    #[test]
    fn records_the_file_operation_of_an_action() {
        let fingerprint = "ab".repeat(32);
        let value = json!({
            "type": "move",
            "status": "rolled_back",
            "duration_ms": 12,
            "operations": [{
                "kind": "move",
                "from": "/home/alice/Factures/a.pdf",
                "to": "/home/alice/Archives/a.pdf",
                "fingerprint": fingerprint
            }]
        });
        let record: ActionRecord = serde_json::from_value(value.clone()).unwrap();

        assert_eq!(record.status, ActionStatus::RolledBack);
        assert_eq!(serde_json::to_value(&record).unwrap(), value);
        assert!(
            !format!("{record:?}").contains("alice"),
            "Debug n'affiche pas les chemins"
        );
    }

    #[test]
    fn records_every_file_produced_by_a_conversion() {
        let operation = |page: u32| {
            json!({
                "kind": "convert",
                "from": "/home/alice/Factures/a.pdf",
                "to": format!("/home/alice/Factures/a_p{page}.png"),
                "fingerprint": Fingerprint::of(&page.to_be_bytes()).to_string()
            })
        };
        let value = json!({
            "type": "convert",
            "status": "success",
            "duration_ms": 340,
            "operations": [operation(1), operation(2)]
        });
        let record: ActionRecord = serde_json::from_value(value.clone()).unwrap();

        assert_eq!(record.operations.len(), 2);
        assert!(record.operations[0].kind.creates_a_file());
        assert_eq!(serde_json::to_value(&record).unwrap(), value);
    }

    #[test]
    fn reads_the_waiting_zone_status() {
        let status: ExecutionStatus =
            serde_json::from_value(json!("sent_to_waiting_zone")).unwrap();
        assert_eq!(status, ExecutionStatus::SentToWaitingZone);
    }
}
