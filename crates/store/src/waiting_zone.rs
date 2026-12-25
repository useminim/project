//! Dépôt de la zone d'attente.

use minim_core::ports::{StoreError, WaitingZoneRepository};
use minim_core::{DocumentId, WaitingEntry};
use rusqlite::params;

use crate::database::Database;
use crate::dates::nanos;
use crate::errors::{corrupted, unavailable};

/// [`WaitingZoneRepository`] dans la base chiffrée.
#[derive(Debug, Clone)]
pub struct SqliteWaitingZoneRepository {
    database: Database,
}

impl SqliteWaitingZoneRepository {
    pub(crate) const fn new(database: Database) -> Self {
        Self { database }
    }
}

impl WaitingZoneRepository for SqliteWaitingZoneRepository {
    fn put(&self, entry: &WaitingEntry) -> Result<(), StoreError> {
        let body = serde_json::to_string(entry).map_err(corrupted)?;
        self.database
            .lock()
            .execute(
                "INSERT INTO waiting_entries (document_id, entered_at, body) VALUES (?1, ?2, ?3)
                 ON CONFLICT (document_id) DO UPDATE SET
                     entered_at = excluded.entered_at,
                     body = excluded.body",
                params![
                    entry.document_id.to_string(),
                    nanos(entry.entered_at)?,
                    body
                ],
            )
            .map_err(unavailable)?;
        Ok(())
    }

    fn list(&self) -> Result<Vec<WaitingEntry>, StoreError> {
        let connection = self.database.lock();
        let mut statement = connection
            .prepare("SELECT body FROM waiting_entries ORDER BY entered_at, document_id")
            .map_err(unavailable)?;
        let bodies = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(unavailable)?;
        bodies
            .map(|body| serde_json::from_str(&body.map_err(unavailable)?).map_err(corrupted))
            .collect()
    }

    fn remove(&self, document_id: DocumentId) -> Result<bool, StoreError> {
        let removed = self
            .database
            .lock()
            .execute(
                "DELETE FROM waiting_entries WHERE document_id = ?1",
                [document_id.to_string()],
            )
            .map_err(unavailable)?;
        Ok(removed > 0)
    }
}
