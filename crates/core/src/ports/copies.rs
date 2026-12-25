//! Copies chiffrées des documents (D-40) : un document en zone d'attente en
//! garde une, qui survit au déplacement ou à la suppression de l'original.

use std::io;
use std::path::Path;

use crate::id::DocumentId;

/// Copies chiffrées, une par document. Une copie n'existe jamais en clair
/// sur le disque.
pub trait DocumentCopies: Send + Sync {
    /// Garde une copie chiffrée du fichier `source` pour le document `id`,
    /// ou remplace la précédente.
    ///
    /// # Erreurs
    ///
    /// Renvoie une erreur si le fichier ne peut pas être lu ou la copie
    /// écrite ; aucune copie partielle ne reste alors.
    fn store(&self, id: DocumentId, source: &Path) -> io::Result<()>;

    /// Contenu déchiffré de la copie du document `id`.
    ///
    /// # Erreurs
    ///
    /// `ErrorKind::NotFound` s'il n'y a pas de copie ; `ErrorKind::InvalidData`
    /// si elle est endommagée, modifiée ou ne se déchiffre pas.
    fn read(&self, id: DocumentId) -> io::Result<Vec<u8>>;

    /// Supprime la copie du document `id`. Renvoie `false` s'il n'y en avait
    /// pas.
    ///
    /// # Erreurs
    ///
    /// Renvoie une erreur si la copie ne peut pas être supprimée.
    fn remove(&self, id: DocumentId) -> io::Result<bool>;

    /// Documents qui ont une copie.
    ///
    /// # Erreurs
    ///
    /// Renvoie une erreur si les copies ne peuvent pas être listées.
    fn stored(&self) -> io::Result<Vec<DocumentId>>;
}
