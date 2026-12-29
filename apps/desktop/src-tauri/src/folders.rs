//! Dossiers de l'application : logs, données locales et emplacement de la clé
//! de la base.
//!
//! Compilée avec la fonctionnalité `e2e` (tests de bout en bout seulement),
//! l'application lit la variable `MINIM_E2E_DIR` : tout ce qu'elle écrit y
//! reste, et la clé de la base y est gardée dans un fichier. Le trousseau et
//! les dossiers de l'utilisateur ne sont jamais touchés.

use std::path::PathBuf;

use tauri::Manager as _;

use crate::storage::KeyStorage;

/// Variable lue par le build des tests de bout en bout.
#[cfg(feature = "e2e")]
pub const E2E_DIR_VARIABLE: &str = "MINIM_E2E_DIR";

/// Dossiers utilisés par l'application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    /// Logs.
    pub logs: PathBuf,
    /// Données locales (base, copies chiffrées).
    pub data: PathBuf,
    /// Emplacement de la clé de la base.
    pub key_storage: KeyStorage,
}

impl Folders {
    /// Dossiers isolés dans `root`, pour les tests de bout en bout.
    #[must_use]
    pub fn isolated(root: &std::path::Path) -> Self {
        Self {
            logs: root.join("logs"),
            data: root.join("data"),
            key_storage: KeyStorage::File,
        }
    }
}

/// Dossiers de l'application : ceux du système, ou, dans le build des tests de
/// bout en bout, ceux de `MINIM_E2E_DIR` quand elle est définie.
///
/// # Erreurs
///
/// Renvoie une erreur si Tauri ne trouve pas les dossiers du système.
pub fn resolve(app: &tauri::App) -> tauri::Result<Folders> {
    #[cfg(feature = "e2e")]
    if let Some(root) = std::env::var_os(E2E_DIR_VARIABLE).filter(|root| !root.is_empty()) {
        return Ok(Folders::isolated(std::path::Path::new(&root)));
    }
    Ok(Folders {
        logs: app.path().app_log_dir()?,
        data: app.path().app_local_data_dir()?,
        key_storage: KeyStorage::Keychain,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_everything_inside_the_isolated_folder() {
        let root = std::path::Path::new("racine");

        let folders = Folders::isolated(root);

        assert!(folders.logs.starts_with(root));
        assert!(folders.data.starts_with(root));
        assert_eq!(folders.key_storage, KeyStorage::File);
    }
}
