//! Modèle métier et moteur de workflows : modèle, validation, déclencheurs, chaîne d'actions et ports (traits).
//!
//! Ces types font foi pour le modèle de données ; leur forme JSON est celle
//! échangée avec l'interface et synchronisée avec le cloud.

pub mod account;
pub mod action;
pub mod actions;
pub mod document;
pub mod execution;
pub mod field;
pub mod fingerprint;
pub mod history;
pub mod id;
pub mod ingestion;
pub mod matching;
pub mod ports;
pub mod profile;
pub mod redacted;
pub mod service;
pub mod template;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod trial;
pub mod trigger;
pub mod waiting_zone;
pub mod workflow;

pub use account::{AccountService, AccountStatus, SignUpResult};
pub use action::{
    Action, ActionKind, ConvertFormat, DEFAULT_DPI, DEFAULT_JPEG_QUALITY, DPI_RANGE, ExportFormat,
};
pub use document::{
    Document, DocumentOrigin, DocumentStatus, DocumentSummary, StatusTransitionError,
};
pub use execution::{ActionRecord, ActionStatus, ExecutionLog, ExecutionStatus};
pub use field::{FieldName, FieldNameError};
pub use fingerprint::{Fingerprint, FingerprintError};
pub use history::{
    DEFAULT_RETENTION_DAYS, HistoryAction, HistoryEntry, HistoryService, MAX_RETENTION_DAYS,
    RetentionError, UndoError, UndoRefusal,
};
pub use id::{DocumentId, IdError, OrganizationId, ProfileId, RunId, UserId, WorkflowId};
pub use ingestion::{
    IngestionError, IngestionService, IngestionStores, OriginalProcessing, Preview, Processing,
    Reception, WaitingFailure, WaitingItem,
};
pub use profile::{DetectedField, DocumentProfile, FileInfo, TextSource};
pub use redacted::{REDACTED, Redacted};
pub use service::{LOCAL_OWNER, WorkflowDraft, WorkflowService, WorkflowServiceError};
pub use template::{Segment, Template, TemplateError};
pub use trial::{TrialError, TrialOutcome, TrialService};
pub use trigger::{Condition, ConditionCategory, MatchMode, MatchResult, Trigger, TriggerSource};
pub use waiting_zone::{WaitingEntry, WaitingReason};
pub use workflow::{
    CURRENT_SCHEMA_VERSION, MAX_CONDITION_DEPTH, MAX_NAME_LENGTH, Owner, ValidationError,
    ValidationErrorKind, Workflow,
};
