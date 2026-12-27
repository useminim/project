//! Zone d'attente : les documents qui attendent une décision, et les
//! décisions possibles (appliquer un workflow, traiter quand même, retirer
//! de la liste). Chaque modification émet [`WAITING_ZONE_CHANGED`].

use minim_core::{DocumentId, IngestionService, WaitingItem, WorkflowId};
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter as _, Runtime, State};

use super::blocking;
use crate::error::{CommandError, ErrorCode};
use crate::ingestion::FileOutcome;

/// Événement émis quand la zone d'attente change (décision, fin d'un lot).
pub const WAITING_ZONE_CHANGED: &str = "waiting_zone_changed";

/// Service d'ingestion, absent si le stockage local n'a pas pu être ouvert.
#[derive(Clone)]
pub struct WaitingZone(pub Option<IngestionService>);

impl WaitingZone {
    fn service(&self) -> Result<IngestionService, CommandError> {
        self.0
            .clone()
            .ok_or_else(|| CommandError::new(ErrorCode::StorageUnavailable))
    }
}

/// Signale à l'interface que la zone d'attente a changé.
pub fn changed<R: Runtime>(app: &AppHandle<R>) {
    if app.emit(WAITING_ZONE_CHANGED, ()).is_err() {
        tracing::warn!("événement {WAITING_ZONE_CHANGED} non émis");
    }
}

/// Documents en zone d'attente, du plus ancien au plus récent.
#[tauri::command]
pub async fn list_waiting_documents(
    waiting_zone: State<'_, WaitingZone>,
) -> Result<Vec<WaitingItem>, CommandError> {
    let service = waiting_zone.service()?;
    blocking(move || Ok(service.waiting()?)).await
}

/// Applique le workflow `workflow_id`, choisi par l'utilisateur, au document.
#[tauri::command]
pub async fn apply_workflow_to_document<R: Runtime>(
    app: AppHandle<R>,
    waiting_zone: State<'_, WaitingZone>,
    id: DocumentId,
    workflow_id: WorkflowId,
) -> Result<FileOutcome, CommandError> {
    let service = waiting_zone.service()?;
    let outcome = blocking(move || Ok(service.apply_workflow(id, workflow_id)?.into())).await;
    changed(&app);
    outcome
}

/// Traite le document par correspondance, même s'il a déjà été traité
/// (« Traiter quand même »), ou de nouveau après un échec.
#[tauri::command]
pub async fn process_document_again<R: Runtime>(
    app: AppHandle<R>,
    waiting_zone: State<'_, WaitingZone>,
    id: DocumentId,
) -> Result<FileOutcome, CommandError> {
    let service = waiting_zone.service()?;
    let outcome = blocking(move || Ok(service.process(id)?.into())).await;
    changed(&app);
    outcome
}

/// Retire le document de la liste : minim ne le traite plus. Le fichier de
/// l'utilisateur n'est pas touché (D-39).
#[tauri::command]
pub async fn remove_from_waiting_zone<R: Runtime>(
    app: AppHandle<R>,
    waiting_zone: State<'_, WaitingZone>,
    id: DocumentId,
) -> Result<(), CommandError> {
    let service = waiting_zone.service()?;
    let removed = blocking(move || Ok(service.ignore(id)?)).await;
    changed(&app);
    removed
}

/// Aperçu du document : les octets de l'image (vide s'il n'y en a pas),
/// transmis tels quels, sans passer par JSON.
#[tauri::command]
pub async fn preview_waiting_document(
    waiting_zone: State<'_, WaitingZone>,
    id: DocumentId,
) -> Result<Response, CommandError> {
    let service = waiting_zone.service()?;
    blocking(move || {
        let preview = service.preview(id)?;
        Ok(Response::new(
            preview.map(|preview| preview.data).unwrap_or_default(),
        ))
    })
    .await
}

#[cfg(test)]
mod tests;
