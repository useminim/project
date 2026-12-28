//! Dépôt des réglages de l'application.

use minim_core::ports::{SettingsRepository, StoreError};
use rusqlite::{OptionalExtension as _, params};

use crate::database::Database;
use crate::errors::unavailable;

/// [`SettingsRepository`] dans la base chiffrée.
#[derive(Debug, Clone)]
pub struct SqliteSettingsRepository {
    database: Database,
}

impl SqliteSettingsRepository {
    pub(crate) const fn new(database: Database) -> Self {
        Self { database }
    }
}

impl SettingsRepository for SqliteSettingsRepository {
    fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        self.database
            .lock()
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()
            .map_err(unavailable)
    }

    fn set(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.database
            .lock()
            .execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map_err(unavailable)?;
        Ok(())
    }
}
