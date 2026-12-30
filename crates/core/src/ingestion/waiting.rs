//! Zone d'attente vue par l'utilisateur : chaque document avec ce qui
//! explique sa présence, et un aperçu tiré de sa copie chiffrée (D-40).

use std::io;

use jiff::Timestamp;
use serde::Serialize;

use super::{IngestionError, IngestionService};
use crate::action::ActionKind;
use crate::document::DocumentSummary;
use crate::execution::{ActionStatus, ExecutionStatus};
use crate::id::{DocumentId, WorkflowId};
use crate::ports::{DocumentKind, ImageFormat, RenderOptions};
use crate::waiting_zone::WaitingReason;

/// Résolution de l'aperçu d'une page : assez pour la reconnaître, assez peu
/// pour rester rapide.
const PREVIEW_DPI: u16 = 60;

/// Document en zone d'attente, tel que l'interface l'affiche.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct WaitingItem {
    /// Le document, sans son chemin.
    pub document: DocumentSummary,
    /// Pourquoi il attend.
    pub reason: WaitingReason,
    /// Depuis quand.
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub entered_at: Timestamp,
    /// Le fichier est toujours à son emplacement. Sinon, seule sa copie
    /// chiffrée reste : il peut être retiré de la liste, pas traité.
    pub file_present: bool,
    /// Pour une action en échec : laquelle, et pourquoi.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<WaitingFailure>,
    /// Pour un contenu déjà traité : quand, et par quel workflow.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original: Option<OriginalProcessing>,
}

/// Action en échec qui a mis le document en zone d'attente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct WaitingFailure {
    /// Action qui a échoué.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<ActionKind>,
    /// Code de l'échec (`FailureCode`), à traduire par l'interface.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Premier traitement d'un contenu reçu de nouveau.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct OriginalProcessing {
    /// Workflow qui l'a traité.
    pub workflow_id: WorkflowId,
    /// Quand.
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub processed_at: Timestamp,
}

/// Aperçu d'un document : une image de sa première page.
#[derive(Clone, PartialEq, Eq)]
pub struct Preview {
    /// Type de l'image (`image/png`, `image/jpeg`).
    pub mime: &'static str,
    /// L'image.
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Preview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Preview")
            .field("mime", &self.mime)
            .field("bytes", &self.data.len())
            .finish()
    }
}

/// Arrête le rendu après la première page.
#[derive(Debug, thiserror::Error)]
#[error("première page obtenue")]
struct FirstPageOnly;

impl IngestionService {
    /// Documents en zone d'attente, du plus ancien au plus récent, avec ce qui
    /// explique leur présence.
    ///
    /// # Erreurs
    ///
    /// [`IngestionError::Store`] si le stockage échoue.
    pub fn waiting(&self) -> Result<Vec<WaitingItem>, IngestionError> {
        let mut items = Vec::new();
        for entry in self.waiting_zone.list()? {
            // Une entrée sans document (base restaurée à moitié) est ignorée.
            let Some(document) = self.documents.get(entry.document_id)? else {
                continue;
            };
            let failure = match &entry.reason {
                WaitingReason::ActionFailed { run_id, .. } => self
                    .logs
                    .for_document(document.id)?
                    .into_iter()
                    .find(|log| log.id == *run_id)
                    .map(|log| WaitingFailure {
                        action: log
                            .actions
                            .iter()
                            .find(|action| action.status == ActionStatus::Failed)
                            .map(|action| action.kind),
                        error: log.error,
                    }),
                _ => None,
            };
            let original = match &entry.reason {
                WaitingReason::AlreadyProcessed { original_id } => self
                    .logs
                    .for_document(*original_id)?
                    .into_iter()
                    .rfind(|log| log.status == ExecutionStatus::Success)
                    .map(|log| OriginalProcessing {
                        workflow_id: log.workflow_id,
                        processed_at: log.started_at,
                    }),
                _ => None,
            };
            items.push(WaitingItem {
                file_present: self.fs.exists(&document.path),
                document: document.summary(),
                reason: entry.reason,
                entered_at: entry.entered_at,
                failure,
                original,
            });
        }
        Ok(items)
    }

    /// Aperçu du document `id` : sa première page pour un PDF, l'image
    /// elle-même pour une image ; `None` pour les autres formats. Il est tiré
    /// de la copie chiffrée, ou du fichier s'il n'y a pas de copie, et ne
    /// passe que par la mémoire.
    ///
    /// # Erreurs
    ///
    /// [`IngestionError::UnknownDocument`] si le document n'existe pas,
    /// [`IngestionError::File`] si ni la copie ni le fichier ne se lisent ou
    /// si le rendu échoue.
    pub fn preview(&self, id: DocumentId) -> Result<Option<Preview>, IngestionError> {
        let document = self
            .documents
            .get(id)?
            .ok_or(IngestionError::UnknownDocument)?;
        let mime = match document.kind {
            DocumentKind::Pdf | DocumentKind::Png => "image/png",
            DocumentKind::Jpeg => "image/jpeg",
            DocumentKind::Tiff | DocumentKind::Docx | DocumentKind::Xlsx => return Ok(None),
        };
        let content = match self.copies.read(id) {
            Ok(content) => content,
            Err(_) => self.fs.read(&document.path).map_err(IngestionError::File)?,
        };
        if document.kind != DocumentKind::Pdf {
            return Ok(Some(Preview {
                mime,
                data: content,
            }));
        }
        if content.len() as u64 > self.converter.max_input_bytes() {
            return Ok(None);
        }
        let mut first = None;
        let rendered = self.converter.pdf_to_images(
            &content,
            RenderOptions {
                format: ImageFormat::Png,
                dpi: PREVIEW_DPI,
            },
            &mut |_, image| {
                first = Some(image);
                Err(io::Error::other(FirstPageOnly))
            },
        );
        match (first, rendered) {
            (Some(data), _) => Ok(Some(Preview { mime, data })),
            (None, Ok(_)) => Ok(None),
            (None, Err(error)) => Err(IngestionError::File(io::Error::other(error))),
        }
    }
}
