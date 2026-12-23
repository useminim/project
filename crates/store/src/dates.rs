//! Dates enregistrées dans les colonnes de tri.

use chrono::{DateTime, Utc};
use minim_core::ports::StoreError;

use crate::errors::corrupted;

/// Date en nanosecondes depuis l'époque Unix, pour trier et filtrer.
pub(crate) fn nanos(date: DateTime<Utc>) -> Result<i64, StoreError> {
    date.timestamp_nanos_opt()
        .ok_or_else(|| corrupted(DateOutOfRange))
}

#[derive(Debug, thiserror::Error)]
#[error("date hors de la plage enregistrable (1677-2262)")]
struct DateOutOfRange;
