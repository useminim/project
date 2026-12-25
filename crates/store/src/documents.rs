//! Dépôt des documents reçus.

use minim_core::ports::{DocumentRepository, StoreError};
use minim_core::{Document, DocumentId, DocumentStatus, Fingerprint};
use rusqlite::{OptionalExtension as _, ToSql, params};

use crate::database::Database;
use crate::dates::nanos;
use crate::errors::{corrupted, unavailable};

/// [`DocumentRepository`] dans la base chiffrée.
///
/// Le chemin et le nom du fichier ne sont que dans le corps JSON, chiffré
/// comme toute la base ; les colonnes de tri n'en contiennent rien.
#[derive(Debug, Clone)]
pub struct SqliteDocumentRepository {
    database: Database,
}

impl SqliteDocumentRepository {
    pub(crate) const fn new(database: Database) -> Self {
        Self { database }
    }

    fn query(&self, sql: &str, params: &[&dyn ToSql]) -> Result<Vec<Document>, StoreError> {
        let connection = self.database.lock();
        let mut statement = connection.prepare(sql).map_err(unavailable)?;
        let bodies = statement
            .query_map(params, |row| row.get::<_, String>(0))
            .map_err(unavailable)?;
        bodies
            .map(|body| from_json(&body.map_err(unavailable)?))
            .collect()
    }
}

fn to_json(document: &Document) -> Result<String, StoreError> {
    serde_json::to_string(document).map_err(corrupted)
}

fn from_json(body: &str) -> Result<Document, StoreError> {
    serde_json::from_str(body).map_err(corrupted)
}

/// Nom du statut, identique à sa forme JSON (vérifié par un test).
const fn status_name(status: DocumentStatus) -> &'static str {
    match status {
        DocumentStatus::Pending => "pending",
        DocumentStatus::Processing => "processing",
        DocumentStatus::Processed => "processed",
        DocumentStatus::Waiting => "waiting",
        DocumentStatus::Failed => "failed",
        DocumentStatus::Ignored => "ignored",
    }
}

impl DocumentRepository for SqliteDocumentRepository {
    fn save(&self, document: &Document) -> Result<(), StoreError> {
        self.database
            .lock()
            .execute(
                "INSERT INTO documents (id, sha256, status, received_at, body)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (id) DO UPDATE SET
                     sha256 = excluded.sha256,
                     status = excluded.status,
                     received_at = excluded.received_at,
                     body = excluded.body",
                params![
                    document.id.to_string(),
                    document.sha256.to_string(),
                    status_name(document.status),
                    nanos(document.received_at)?,
                    to_json(document)?
                ],
            )
            .map_err(unavailable)?;
        Ok(())
    }

    fn get(&self, id: DocumentId) -> Result<Option<Document>, StoreError> {
        let body: Option<String> = self
            .database
            .lock()
            .query_row(
                "SELECT body FROM documents WHERE id = ?1",
                [id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(unavailable)?;
        body.as_deref().map(from_json).transpose()
    }

    fn find_by_hash(&self, sha256: &Fingerprint) -> Result<Option<Document>, StoreError> {
        let mut found = self.query(
            "SELECT body FROM documents WHERE sha256 = ?1 ORDER BY received_at, id LIMIT 1",
            &[&sha256.to_string()],
        )?;
        Ok(found.pop())
    }

    fn update_status(&self, id: DocumentId, status: DocumentStatus) -> Result<bool, StoreError> {
        let mut connection = self.database.lock();
        let transaction = connection.transaction().map_err(unavailable)?;
        let body: Option<String> = transaction
            .query_row(
                "SELECT body FROM documents WHERE id = ?1",
                [id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(unavailable)?;
        let Some(body) = body else {
            return Ok(false);
        };
        let mut document = from_json(&body)?;
        document
            .transition(status)
            .map_err(|error| StoreError::InvalidTransition {
                id: id.to_string(),
                from: error.from,
                to: error.to,
            })?;
        transaction
            .execute(
                "UPDATE documents SET status = ?2, body = ?3 WHERE id = ?1",
                params![id.to_string(), status_name(status), to_json(&document)?],
            )
            .map_err(unavailable)?;
        transaction.commit().map_err(unavailable)?;
        Ok(true)
    }

    fn list_by_status(&self, status: DocumentStatus) -> Result<Vec<Document>, StoreError> {
        self.query(
            "SELECT body FROM documents WHERE status = ?1 ORDER BY received_at, id",
            &[&status_name(status)],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_statuses_like_their_json_form() {
        for status in [
            DocumentStatus::Pending,
            DocumentStatus::Processing,
            DocumentStatus::Processed,
            DocumentStatus::Waiting,
            DocumentStatus::Failed,
            DocumentStatus::Ignored,
        ] {
            assert_eq!(
                serde_json::to_value(status).unwrap(),
                serde_json::Value::from(status_name(status))
            );
        }
    }
}
