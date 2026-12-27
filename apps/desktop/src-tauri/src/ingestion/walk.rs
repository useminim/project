//! Fichiers à recevoir à partir de ce que l'utilisateur dépose : les
//! fichiers tels quels, et le contenu des dossiers, parcourus en profondeur.
//!
//! Dans un dossier, minim ignore ce que l'utilisateur ne voit pas ou ne
//! choisirait pas : fichiers cachés et fichiers système, raccourcis Windows
//! (`.lnk`), liens symboliques (jamais suivis, donc pas de boucle). Un
//! fichier déposé directement est toujours reçu : c'est un choix explicite.

use std::fs;
use std::path::{Path, PathBuf};

use walkdir::{DirEntry, WalkDir};

/// Fichiers que les systèmes créent d'eux-mêmes dans les dossiers.
const SYSTEM_FILES: &[&str] = &["desktop.ini", "thumbs.db", "ehthumbs.db", "icon\r"];

/// Résultat du parcours.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Expanded {
    /// Fichiers à recevoir, dans l'ordre du dépôt puis de l'arborescence.
    pub files: Vec<PathBuf>,
    /// Fichiers au-delà de la limite du lot, non retenus.
    pub over_limit: usize,
}

/// Développe `dropped` en fichiers, au plus `limit`. Un chemin absent est
/// gardé tel quel : la réception le signalera introuvable.
pub fn expand(dropped: &[PathBuf], limit: usize) -> Expanded {
    let mut expanded = Expanded::default();
    let push = |expanded: &mut Expanded, path: PathBuf| {
        if expanded.files.len() < limit {
            expanded.files.push(path);
        } else {
            expanded.over_limit += 1;
        }
    };
    for path in dropped {
        let is_dir = fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir());
        if !is_dir {
            push(&mut expanded, path.clone());
            continue;
        }
        let walker = WalkDir::new(path)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
            // La racine est le dossier déposé : elle n'est jamais écartée.
            .filter_entry(|entry| entry.depth() == 0 || is_visible(entry));
        for entry in walker {
            match entry {
                Ok(entry) if entry.file_type().is_file() => {
                    push(&mut expanded, entry.into_path());
                }
                Ok(_) => {}
                Err(error) => {
                    // Dossier illisible (droits) : on continue avec le reste.
                    tracing::warn!(depth = error.depth(), "élément d'un dossier illisible");
                }
            }
        }
    }
    expanded
}

/// L'utilisateur voit cet élément et pourrait le vouloir traiter.
fn is_visible(entry: &DirEntry) -> bool {
    if entry.path_is_symlink() {
        return false;
    }
    let name = entry.file_name().to_string_lossy().to_lowercase();
    if name.starts_with('.') || SYSTEM_FILES.contains(&name.as_str()) {
        return false;
    }
    if entry.file_type().is_file() && name.ends_with(".lnk") {
        return false;
    }
    !has_hidden_attribute(entry.path())
}

/// Attributs « caché » ou « système » de Windows.
#[cfg(windows)]
fn has_hidden_attribute(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.file_attributes() & (HIDDEN | SYSTEM) != 0)
}

#[cfg(not(windows))]
const fn has_hidden_attribute(_path: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, b"x").unwrap();
    }

    fn names(expanded: &Expanded, root: &Path) -> Vec<String> {
        expanded
            .files
            .iter()
            .map(|path| {
                path.strip_prefix(root)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect()
    }

    #[test]
    fn walks_folders_and_skips_what_the_user_does_not_see() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Factures");
        for name in [
            "2026/janvier/facture-1.pdf",
            "2026/février/facture d'été.pdf",
            "lisez-moi.txt",
            ".DS_Store",
            ".cache/vieux.pdf",
            "Thumbs.db",
            "desktop.ini",
            "raccourci.lnk",
        ] {
            touch(&root.join(name));
        }
        fs::create_dir_all(root.join("vide")).unwrap();

        let expanded = expand(std::slice::from_ref(&root), 100);

        assert_eq!(
            names(&expanded, &root),
            [
                "2026/février/facture d'été.pdf",
                "2026/janvier/facture-1.pdf",
                "lisez-moi.txt"
            ]
        );
        assert_eq!(expanded.over_limit, 0);
    }

    #[test]
    fn keeps_files_dropped_directly_even_hidden_or_missing() {
        let dir = tempfile::tempdir().unwrap();
        let hidden = dir.path().join(".scan.pdf");
        touch(&hidden);
        let missing = dir.path().join("absent.pdf");

        let expanded = expand(&[hidden.clone(), missing.clone()], 100);

        assert_eq!(expanded.files, [hidden, missing]);
    }

    #[cfg(unix)]
    #[test]
    fn never_follows_symbolic_links() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Dossier");
        touch(&root.join("a.pdf"));
        // Lien vers le dossier lui-même : une boucle s'il était suivi.
        std::os::unix::fs::symlink(&root, root.join("boucle")).unwrap();
        std::os::unix::fs::symlink(root.join("a.pdf"), root.join("lien.pdf")).unwrap();

        let expanded = expand(std::slice::from_ref(&root), 100);

        assert_eq!(names(&expanded, &root), ["a.pdf"]);
    }

    #[cfg(windows)]
    #[test]
    fn skips_files_with_the_windows_hidden_attribute() {
        let dir = tempfile::tempdir().unwrap();
        touch(&dir.path().join("visible.pdf"));
        let hidden = dir.path().join("caché.pdf");
        touch(&hidden);
        let status = std::process::Command::new("attrib")
            .arg("+h")
            .arg(&hidden)
            .status()
            .unwrap();
        assert!(status.success());

        let expanded = expand(&[dir.path().to_owned()], 100);

        assert_eq!(names(&expanded, dir.path()), ["visible.pdf"]);
    }

    #[test]
    fn stops_at_the_batch_limit() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..5 {
            touch(&dir.path().join(format!("{n}.pdf")));
        }

        let expanded = expand(&[dir.path().to_owned()], 3);

        assert_eq!(expanded.files.len(), 3);
        assert_eq!(expanded.over_limit, 2);
    }

    #[test]
    fn handles_long_paths_and_special_characters() {
        let dir = tempfile::tempdir().unwrap();
        let mut deep = dir.path().join("Dossier très long");
        // Plus de 260 caractères : la limite historique des chemins Windows.
        while deep.as_os_str().len() < 300 {
            deep = deep.join("Sous-dossier avec accents éèà & (parenthèses) #1");
        }
        let file = deep.join("Facture n°42 – client « Dupont ».pdf");
        touch(&file);

        let expanded = expand(&[dir.path().to_owned()], 100);

        assert_eq!(expanded.files, [file]);
    }
}
