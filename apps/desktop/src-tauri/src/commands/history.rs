//! Historique des exécutions : liste filtrée, annulation, et durée de
//! conservation du journal. L'annulation émet [`HISTORY_CHANGED`].

use minim_core::ports::ExecutionLogQuery;
use minim_core::{HistoryEntry, HistoryService, RunId};
use tauri::{AppHandle, Emitter as _, Runtime, State};

use super::blocking;
use crate::error::{CommandError, ErrorCode};

/// Événement émis quand l'historique change (annulation).
pub const HISTORY_CHANGED: &str = "history_changed";

/// Nombre maximal d'exécutions renvoyées en une fois.
const MAX_PAGE: usize = 200;

/// Service d'historique, absent si le stockage local n'a pas pu être ouvert.
#[derive(Clone)]
pub struct History(pub Option<HistoryService>);

impl History {
    fn service(&self) -> Result<HistoryService, CommandError> {
        self.0
            .clone()
            .ok_or_else(|| CommandError::new(ErrorCode::StorageUnavailable))
    }
}

/// Exécutions qui répondent à `query`, de la plus récente à la plus ancienne
/// (au plus 200 à la fois).
#[tauri::command]
pub async fn list_executions(
    history: State<'_, History>,
    query: ExecutionLogQuery,
) -> Result<Vec<HistoryEntry>, CommandError> {
    let service = history.service()?;
    let query = ExecutionLogQuery {
        limit: query.limit.min(MAX_PAGE),
        ..query
    };
    blocking(move || {
        service
            .search(&query)
            .map_err(|error| CommandError::internal(&error))
    })
    .await
}

/// Annule l'exécution `id` : les fichiers reviennent à leur état d'avant.
/// Refusée, sans rien défaire, si les fichiers ont changé depuis.
#[tauri::command]
pub async fn undo_execution<R: Runtime>(
    app: AppHandle<R>,
    history: State<'_, History>,
    id: RunId,
) -> Result<(), CommandError> {
    let service = history.service()?;
    let result = blocking(move || Ok(service.undo(id)?)).await;
    if result.is_ok() && app.emit(HISTORY_CHANGED, ()).is_err() {
        tracing::warn!("événement {HISTORY_CHANGED} non émis");
    }
    result
}

/// Durée de conservation du journal, en jours.
#[tauri::command]
pub async fn get_history_retention(history: State<'_, History>) -> Result<u32, CommandError> {
    let service = history.service()?;
    blocking(move || {
        service
            .retention_days()
            .map_err(|error| CommandError::internal(&error))
    })
    .await
}

/// Change la durée de conservation du journal (de 1 à 3 650 jours) ; les
/// exécutions plus anciennes sont supprimées au prochain démarrage.
#[tauri::command]
pub async fn set_history_retention(
    history: State<'_, History>,
    days: u32,
) -> Result<(), CommandError> {
    let service = history.service()?;
    blocking(move || Ok(service.set_retention_days(days)?)).await
}

#[cfg(test)]
mod tests;
