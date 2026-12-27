//! Réception de fichiers : envoi d'un lot à la file de traitement, et
//! annulation. L'avancement arrive par les événements `ingestion_progress` et
//! `ingestion_finished`.

use std::path::PathBuf;

use tauri::State;

use crate::error::{CommandError, ErrorCode};
use crate::ingestion::{IngestionQueue, Work};

/// File de traitement, absente si le stockage local n'a pas pu être ouvert.
#[derive(Clone)]
pub struct Ingestion(pub Option<IngestionQueue>);

impl Ingestion {
    fn queue(&self) -> Result<&IngestionQueue, CommandError> {
        self.0
            .as_ref()
            .ok_or_else(|| CommandError::new(ErrorCode::StorageUnavailable))
    }
}

/// Envoie les fichiers `paths` à la file de traitement et renvoie le numéro
/// du lot. Refuse un lot plus grand que la limite.
#[tauri::command]
pub fn ingest_paths(
    ingestion: State<'_, Ingestion>,
    paths: Vec<PathBuf>,
) -> Result<u64, CommandError> {
    let queue = ingestion.queue()?;
    if paths.is_empty() || paths.len() > queue.limits().max_files {
        return Err(CommandError::new(ErrorCode::ValidationFailed));
    }
    queue
        .submit(Work::Files(paths))
        .map_err(|error| CommandError::internal(&error))
}

/// Annule le lot `batch` : les fichiers pas encore traités sont écartés.
#[tauri::command]
pub fn cancel_ingestion(ingestion: State<'_, Ingestion>, batch: u64) -> Result<(), CommandError> {
    ingestion.queue()?.cancel(batch);
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tauri::test::mock_builder;

    use super::*;
    use crate::commands::testing::{call, mock_app};

    #[test]
    fn reports_unavailable_storage() {
        let (_app, window) = mock_app(mock_builder().manage(Ingestion(None)));

        let error = call(&window, "ingest_paths", json!({ "paths": ["/a.pdf"] })).unwrap_err();

        assert_eq!(error["code"], "storage_unavailable");
    }
}
