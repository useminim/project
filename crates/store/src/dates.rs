//! Dates enregistrées dans les colonnes de tri.

use jiff::Timestamp;
use minim_core::ports::StoreError;

use crate::errors::corrupted;

/// Date en nanosecondes depuis l'époque Unix, pour trier et filtrer.
pub(crate) fn nanos(date: Timestamp) -> Result<i64, StoreError> {
    i64::try_from(date.as_nanosecond()).map_err(|_| corrupted(DateOutOfRange))
}

#[derive(Debug, thiserror::Error)]
#[error("date hors de la plage enregistrable (1677-2262)")]
struct DateOutOfRange;
