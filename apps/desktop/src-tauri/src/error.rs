//! Erreur renvoyée par toutes les commandes Tauri.
//!
//! L'interface reçoit un `code` stable, une clé de traduction et, au besoin,
//! des détails structurés. Elle ne reçoit jamais le texte d'une erreur système,
//! qui pourrait contenir un chemin ou un nom de fichier : l'erreur source est
//! journalisée côté Rust, puis remplacée par un message générique.

use std::fmt;
use std::io;

use minim_core::ports::AuthError;
use minim_core::{
    IngestionError, RetentionError, TrialError, UndoError, UndoRefusal, ValidationError,
    WorkflowServiceError,
};
use serde::Serialize;

/// Catégorie stable d'une erreur, sérialisée en `snake_case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Les données envoyées par l'interface sont invalides.
    ValidationFailed,
    /// L'élément demandé n'existe pas.
    NotFound,
    /// L'élément a été modifié entre-temps (autre fenêtre, synchronisation) :
    /// il faut le relire.
    Conflict,
    /// Le stockage local n'a pas pu être ouvert au démarrage.
    StorageUnavailable,
    /// E-mail ou mot de passe incorrect.
    InvalidCredentials,
    /// L'adresse e-mail du compte n'a pas encore été confirmée.
    EmailNotConfirmed,
    /// Un compte existe déjà avec cette adresse.
    EmailTaken,
    /// Le mot de passe est trop faible.
    WeakPassword,
    /// Trop de tentatives : il faut patienter.
    RateLimited,
    /// Le serveur est injoignable (pas de réseau).
    Offline,
    /// La session a expiré : il faut se reconnecter.
    SessionExpired,
    /// Les comptes ne sont pas disponibles dans cette version.
    AccountsUnavailable,
    /// Une lecture ou une écriture sur le disque a échoué.
    Io,
    /// Annulation refusée : les fichiers ont changé depuis (raison dans les
    /// détails) ; rien n'a été défait.
    UndoRefused,
    /// Erreur inattendue ; le détail n'est que dans les logs.
    Internal,
}

impl ErrorCode {
    /// Clé de traduction du message affiché à l'utilisateur.
    #[must_use]
    pub const fn message_key(self) -> &'static str {
        match self {
            Self::ValidationFailed => "errors.validation_failed",
            Self::NotFound => "errors.not_found",
            Self::Conflict => "errors.conflict",
            Self::StorageUnavailable => "errors.storage_unavailable",
            Self::InvalidCredentials => "errors.invalid_credentials",
            Self::EmailNotConfirmed => "errors.email_not_confirmed",
            Self::EmailTaken => "errors.email_taken",
            Self::WeakPassword => "errors.weak_password",
            Self::RateLimited => "errors.rate_limited",
            Self::Offline => "errors.offline",
            Self::SessionExpired => "errors.session_expired",
            Self::AccountsUnavailable => "errors.accounts_unavailable",
            Self::Io => "errors.io",
            Self::UndoRefused => "errors.undo_refused",
            Self::Internal => "errors.internal",
        }
    }
}

/// Nature d'une erreur d'entrée-sortie, sans le message du système.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum IoErrorKind {
    /// Le fichier ou le dossier n'existe pas.
    NotFound,
    /// Les droits sont insuffisants.
    PermissionDenied,
    /// Le fichier ou le dossier existe déjà.
    AlreadyExists,
    /// Le disque est plein.
    StorageFull,
    /// Autre erreur d'entrée-sortie.
    Other,
}

impl From<io::ErrorKind> for IoErrorKind {
    fn from(kind: io::ErrorKind) -> Self {
        match kind {
            io::ErrorKind::NotFound => Self::NotFound,
            io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            io::ErrorKind::AlreadyExists => Self::AlreadyExists,
            io::ErrorKind::StorageFull => Self::StorageFull,
            _ => Self::Other,
        }
    }
}

/// Détails structurés d'une erreur, selon sa catégorie.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ErrorDetails {
    /// Problèmes de validation, à afficher ensemble.
    Validation {
        /// Problèmes trouvés.
        issues: Vec<ValidationError>,
    },
    /// Nature de l'erreur d'entrée-sortie.
    Io {
        /// Nature de l'erreur.
        io_kind: IoErrorKind,
    },
    /// Raison d'une annulation refusée.
    Undo {
        /// Raison.
        reason: UndoRefusal,
    },
}

/// Erreur renvoyée à l'interface par une commande Tauri.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CommandError {
    /// Catégorie de l'erreur.
    pub code: ErrorCode,
    /// Clé de traduction du message à afficher.
    pub message_key: String,
    /// Détails structurés, si la catégorie en prévoit.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub details: Option<ErrorDetails>,
}

impl CommandError {
    /// Crée une erreur sans détails.
    #[must_use]
    pub fn new(code: ErrorCode) -> Self {
        Self {
            code,
            message_key: code.message_key().to_owned(),
            details: None,
        }
    }

    /// Erreur inattendue : journalise la source et renvoie un message générique.
    ///
    /// Le texte de `source` est écrit dans les logs : les erreurs des crates ne
    /// doivent donc contenir aucune donnée sensible (voir `minim_core::Redacted`).
    #[must_use]
    pub fn internal(source: &dyn std::error::Error) -> Self {
        tracing::error!(error = %source, "erreur interne");
        Self::new(ErrorCode::Internal)
    }

    fn with_details(mut self, details: ErrorDetails) -> Self {
        self.details = Some(details);
        self
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message_key.as_str())
    }
}

impl std::error::Error for CommandError {}

impl From<Vec<ValidationError>> for CommandError {
    /// Une erreur de validation est attendue : elle n'est journalisée qu'au
    /// niveau `debug`, sans son contenu.
    fn from(issues: Vec<ValidationError>) -> Self {
        tracing::debug!(issues = issues.len(), "validation refusée");
        Self::new(ErrorCode::ValidationFailed).with_details(ErrorDetails::Validation { issues })
    }
}

impl From<WorkflowServiceError> for CommandError {
    fn from(error: WorkflowServiceError) -> Self {
        match error {
            WorkflowServiceError::NotFound => Self::new(ErrorCode::NotFound),
            WorkflowServiceError::Conflict => Self::new(ErrorCode::Conflict),
            WorkflowServiceError::Invalid(issues) => issues.into(),
            // Les erreurs du stockage ne contiennent que des identifiants.
            WorkflowServiceError::Store(error) => Self::internal(&error),
        }
    }
}

impl From<IngestionError> for CommandError {
    fn from(error: IngestionError) -> Self {
        match error {
            IngestionError::UnknownDocument | IngestionError::UnknownWorkflow => {
                Self::new(ErrorCode::NotFound)
            }
            // Déjà traité, ou en cours : il faut relire la liste.
            IngestionError::NotProcessable(_) => Self::new(ErrorCode::Conflict),
            IngestionError::File(error) => error.into(),
            IngestionError::NotAFile => Self::new(ErrorCode::ValidationFailed),
            IngestionError::Store(error) => Self::internal(&error),
        }
    }
}

impl From<UndoError> for CommandError {
    fn from(error: UndoError) -> Self {
        match error {
            UndoError::UnknownRun => Self::new(ErrorCode::NotFound),
            UndoError::Refused(reason) => {
                Self::new(ErrorCode::UndoRefused).with_details(ErrorDetails::Undo { reason })
            }
            UndoError::File(error) => error.into(),
            UndoError::Store(error) => Self::internal(&error),
        }
    }
}

impl From<RetentionError> for CommandError {
    fn from(error: RetentionError) -> Self {
        match error {
            RetentionError::OutOfRange => Self::new(ErrorCode::ValidationFailed),
            RetentionError::Store(error) => Self::internal(&error),
        }
    }
}

impl From<TrialError> for CommandError {
    fn from(error: TrialError) -> Self {
        match error {
            TrialError::Workflow(error) => error.into(),
            TrialError::File(error) => error.into(),
        }
    }
}

impl From<AuthError> for CommandError {
    /// Les erreurs de compte ne contiennent ni e-mail ni jeton.
    fn from(error: AuthError) -> Self {
        let code = match error {
            AuthError::InvalidCredentials => ErrorCode::InvalidCredentials,
            AuthError::EmailNotConfirmed => ErrorCode::EmailNotConfirmed,
            AuthError::EmailTaken => ErrorCode::EmailTaken,
            AuthError::WeakPassword => ErrorCode::WeakPassword,
            AuthError::RateLimited => ErrorCode::RateLimited,
            AuthError::Network => ErrorCode::Offline,
            AuthError::SessionExpired => ErrorCode::SessionExpired,
            AuthError::NotConfigured => ErrorCode::AccountsUnavailable,
            AuthError::Server { .. } => return Self::internal(&error),
        };
        Self::new(code)
    }
}

impl From<io::Error> for CommandError {
    /// Seuls la nature de l'erreur et son code système sont journalisés : le
    /// message d'une erreur d'entrée-sortie peut contenir un chemin.
    fn from(error: io::Error) -> Self {
        let io_kind = IoErrorKind::from(error.kind());
        tracing::error!(
            ?io_kind,
            os_error = error.raw_os_error(),
            "erreur d'entrée-sortie"
        );
        let code = if io_kind == IoErrorKind::NotFound {
            ErrorCode::NotFound
        } else {
            ErrorCode::Io
        };
        Self::new(code).with_details(ErrorDetails::Io { io_kind })
    }
}

#[cfg(test)]
mod tests {
    use minim_core::ValidationErrorKind;
    use serde_json::{Value, json};

    use super::*;

    fn to_json(error: &CommandError) -> Value {
        serde_json::to_value(error).unwrap()
    }

    #[test]
    fn serializes_an_error_without_details() {
        assert_eq!(
            to_json(&CommandError::new(ErrorCode::Internal)),
            json!({ "code": "internal", "message_key": "errors.internal" })
        );
    }

    #[test]
    fn serializes_validation_issues() {
        let error = CommandError::from(vec![
            ValidationError::new("name", ValidationErrorKind::EmptyName),
            ValidationError::new(
                "trigger.conditions[1]",
                ValidationErrorKind::EmptySearchText,
            ),
        ]);

        assert_eq!(
            to_json(&error),
            json!({
                "code": "validation_failed",
                "message_key": "errors.validation_failed",
                "details": {
                    "kind": "validation",
                    "issues": [
                        { "path": "name", "code": "empty_name" },
                        { "path": "trigger.conditions[1]", "code": "empty_search_text" }
                    ]
                }
            })
        );
    }

    #[test]
    fn hides_the_system_message_of_an_io_error() {
        let source = io::Error::new(io::ErrorKind::PermissionDenied, "/home/alice/secret.pdf");
        let error = CommandError::from(source);

        let output = to_json(&error).to_string();
        assert!(!output.contains("alice"));
        assert_eq!(
            to_json(&error),
            json!({
                "code": "io",
                "message_key": "errors.io",
                "details": { "kind": "io", "io_kind": "permission_denied" }
            })
        );
    }

    #[test]
    fn maps_workflow_service_errors() {
        let cases = [
            (WorkflowServiceError::NotFound, ErrorCode::NotFound),
            (WorkflowServiceError::Conflict, ErrorCode::Conflict),
            (
                WorkflowServiceError::Invalid(vec![ValidationError::new(
                    "name",
                    ValidationErrorKind::EmptyName,
                )]),
                ErrorCode::ValidationFailed,
            ),
            (
                WorkflowServiceError::Store(minim_core::ports::StoreError::Unavailable(Box::new(
                    io::Error::other("/home/alice/minim.db"),
                ))),
                ErrorCode::Internal,
            ),
        ];
        for (source, expected) in cases {
            let error = CommandError::from(source);
            assert_eq!(error.code, expected);
            assert!(!to_json(&error).to_string().contains("alice"));
        }
    }

    #[test]
    fn maps_a_missing_file_to_not_found() {
        let error = CommandError::from(io::Error::from(io::ErrorKind::NotFound));

        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(error.message_key, "errors.not_found");
    }

    #[test]
    fn replaces_an_internal_error_with_a_generic_message() {
        let source = io::Error::other("/home/alice/secret.pdf");
        let error = CommandError::internal(&source);

        assert!(!to_json(&error).to_string().contains("alice"));
        assert_eq!(error.details, None);
    }
}
