//! Copies chiffrées des documents en zone d'attente (D-40).
//!
//! Un fichier par document, `<identifiant>.copy`, chiffré par morceaux de
//! 1 Mio en AES-256-GCM (construction STREAM) : un gros fichier ne passe
//! jamais en entier en mémoire à l'écriture. Format :
//!
//! - en-tête de 12 octets : `MNMC`, version (1), préfixe de nonce aléatoire
//!   de 7 octets ;
//! - morceaux chiffrés, chacun suivi de son étiquette de 16 octets. Le nonce
//!   d'un morceau est le préfixe, son numéro (4 octets, gros-boutiste) et un
//!   octet qui vaut 1 pour le dernier morceau.
//!
//! L'en-tête et l'identifiant du document sont authentifiés avec chaque
//! morceau : une copie tronquée, modifiée ou échangée avec celle d'un autre
//! document ne se déchiffre pas. Le nom du fichier d'origine n'apparaît
//! nulle part.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead as _, KeyInit as _, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use minim_core::DocumentId;
use minim_core::ports::DocumentCopies;
use zeroize::Zeroizing;

const MAGIC: &[u8; 4] = b"MNMC";
const VERSION: u8 = 1;
const PREFIX_LEN: usize = 7;
const HEADER_LEN: usize = MAGIC.len() + 1 + PREFIX_LEN;
/// Taille d'un morceau en clair.
const CHUNK: usize = 1024 * 1024;
const TAG_LEN: usize = 16;
const COPY_EXTENSION: &str = "copy";
const PARTIAL_EXTENSION: &str = "tmp";

/// Clé des copies, dérivée de la clé de la base.
pub(crate) type CopyKey = Zeroizing<[u8; 32]>;

/// [`DocumentCopies`] chiffrées dans un dossier.
#[derive(Clone)]
pub struct EncryptedCopies {
    dir: PathBuf,
    cipher: Aes256Gcm,
}

impl fmt::Debug for EncryptedCopies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptedCopies").finish_non_exhaustive()
    }
}

impl EncryptedCopies {
    pub(crate) fn new(dir: PathBuf, key: &CopyKey) -> Self {
        let key: &Key<Aes256Gcm> = &(**key).into();
        Self {
            dir,
            cipher: Aes256Gcm::new(key),
        }
    }

    fn path(&self, id: DocumentId, extension: &str) -> PathBuf {
        self.dir.join(format!("{id}.{extension}"))
    }

    fn write_copy(&self, id: DocumentId, source: &Path, partial: &Path) -> io::Result<()> {
        let mut input = File::open(source)?;
        let mut output = File::create(partial)?;
        let mut header = [0_u8; HEADER_LEN];
        header[..MAGIC.len()].copy_from_slice(MAGIC);
        header[MAGIC.len()] = VERSION;
        getrandom::fill(&mut header[MAGIC.len() + 1..]).map_err(io::Error::other)?;
        output.write_all(&header)?;
        let aad = associated_data(&header, id);

        let mut current = read_up_to(&mut input, CHUNK)?;
        let mut counter = 0_u32;
        loop {
            let next = if current.len() == CHUNK {
                read_up_to(&mut input, CHUNK)?
            } else {
                Vec::new()
            };
            let last = next.is_empty();
            let sealed = self
                .cipher
                .encrypt(
                    &nonce(&header, counter, last),
                    Payload {
                        msg: &current,
                        aad: &aad,
                    },
                )
                .map_err(|_| io::Error::other("chiffrement impossible"))?;
            output.write_all(&sealed)?;
            if last {
                break;
            }
            counter = counter
                .checked_add(1)
                .ok_or_else(|| io::Error::other("fichier trop volumineux"))?;
            current = next;
        }
        output.sync_all()
    }
}

/// Lit jusqu'à `limit` octets, moins seulement à la fin du fichier.
fn read_up_to(input: &mut impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut buffer = Vec::with_capacity(limit);
    input.take(limit as u64).read_to_end(&mut buffer)?;
    Ok(buffer)
}

fn associated_data(header: &[u8; HEADER_LEN], id: DocumentId) -> Vec<u8> {
    let mut aad = header.to_vec();
    aad.extend_from_slice(id.to_string().as_bytes());
    aad
}

fn nonce(header: &[u8; HEADER_LEN], counter: u32, last: bool) -> Nonce<aes_gcm::aead::consts::U12> {
    let mut bytes = [0_u8; 12];
    bytes[..PREFIX_LEN].copy_from_slice(&header[MAGIC.len() + 1..]);
    bytes[PREFIX_LEN..PREFIX_LEN + 4].copy_from_slice(&counter.to_be_bytes());
    bytes[11] = u8::from(last);
    bytes.into()
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "copie endommagée ou illisible")
}

fn remove_if_present(path: &Path) -> io::Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

impl DocumentCopies for EncryptedCopies {
    fn store(&self, id: DocumentId, source: &Path) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let partial = self.path(id, PARTIAL_EXTENSION);
        let result = self
            .write_copy(id, source, &partial)
            .and_then(|()| fs::rename(&partial, self.path(id, COPY_EXTENSION)));
        if result.is_err() {
            // Jamais de copie à moitié écrite.
            let _ = fs::remove_file(&partial);
        }
        result
    }

    fn read(&self, id: DocumentId) -> io::Result<Vec<u8>> {
        let mut input = File::open(self.path(id, COPY_EXTENSION))?;
        let header: [u8; HEADER_LEN] = read_up_to(&mut input, HEADER_LEN)?
            .try_into()
            .map_err(|_| invalid())?;
        if &header[..MAGIC.len()] != MAGIC || header[MAGIC.len()] != VERSION {
            return Err(invalid());
        }
        let aad = associated_data(&header, id);

        let mut content = Vec::new();
        let mut current = read_up_to(&mut input, CHUNK + TAG_LEN)?;
        let mut counter = 0_u32;
        loop {
            let next = if current.len() == CHUNK + TAG_LEN {
                read_up_to(&mut input, CHUNK + TAG_LEN)?
            } else {
                Vec::new()
            };
            let last = next.is_empty();
            let opened = self
                .cipher
                .decrypt(
                    &nonce(&header, counter, last),
                    Payload {
                        msg: &current,
                        aad: &aad,
                    },
                )
                .map_err(|_| invalid())?;
            content.extend_from_slice(&opened);
            if last {
                return Ok(content);
            }
            counter = counter.checked_add(1).ok_or_else(invalid)?;
            current = next;
        }
    }

    fn remove(&self, id: DocumentId) -> io::Result<bool> {
        let partial = remove_if_present(&self.path(id, PARTIAL_EXTENSION))?;
        Ok(remove_if_present(&self.path(id, COPY_EXTENSION))? || partial)
    }

    fn stored(&self) -> io::Result<Vec<DocumentId>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut ids = Vec::new();
        for entry in entries {
            let path = entry?.path();
            let known = path.extension().is_some_and(|extension| {
                extension == COPY_EXTENSION || extension == PARTIAL_EXTENSION
            });
            let id = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| stem.parse::<DocumentId>().ok());
            if known
                && let Some(id) = id
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        ids.sort();
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copies(dir: &Path) -> EncryptedCopies {
        EncryptedCopies::new(dir.join("waiting-copies"), &Zeroizing::new([7_u8; 32]))
    }

    fn id(n: u128) -> DocumentId {
        DocumentId::from_ulid(n.into())
    }

    fn source(dir: &Path, content: &[u8]) -> PathBuf {
        let path = dir.join("ordonnance-DUPONT.pdf");
        fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn reads_back_what_it_stored_whatever_the_size() {
        let dir = tempfile::tempdir().unwrap();
        let copies = copies(dir.path());
        let sizes = [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 2 * CHUNK + 5];
        for (n, size) in (1_u128..).zip(sizes) {
            let content: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let path = source(dir.path(), &content);

            copies.store(id(n), &path).unwrap();

            assert_eq!(copies.read(id(n)).unwrap(), content, "taille {size}");
        }
    }

    #[test]
    fn never_writes_the_content_or_the_name_in_clear() {
        let dir = tempfile::tempdir().unwrap();
        let copies = copies(dir.path());
        let path = source(dir.path(), b"PATIENT DUPONT, ordonnance du 3 mars");

        copies.store(id(1), &path).unwrap();

        let names: Vec<_> = fs::read_dir(dir.path().join("waiting-copies"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [format!("{}.copy", id(1))]);
        let stored = fs::read(dir.path().join("waiting-copies").join(&names[0])).unwrap();
        assert!(!stored.windows(6).any(|window| window == b"DUPONT"));
    }

    #[test]
    fn refuses_a_tampered_truncated_or_swapped_copy() {
        let dir = tempfile::tempdir().unwrap();
        let copies = copies(dir.path());
        let content: Vec<u8> = (0..CHUNK + 10).map(|i| (i % 7) as u8).collect();
        let path = source(dir.path(), &content);
        copies.store(id(1), &path).unwrap();
        copies.store(id(2), &path).unwrap();
        let file = |n| copies.path(id(n), COPY_EXTENSION);
        let original = fs::read(file(1)).unwrap();

        // Un octet modifié.
        let mut tampered = original.clone();
        tampered[HEADER_LEN + 3] ^= 1;
        fs::write(file(1), &tampered).unwrap();
        assert_eq!(
            copies.read(id(1)).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        // Dernier morceau retiré : le morceau restant n'est pas marqué dernier.
        fs::write(file(1), &original[..HEADER_LEN + CHUNK + TAG_LEN]).unwrap();
        assert_eq!(
            copies.read(id(1)).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        // Copie d'un autre document mise à sa place.
        fs::copy(file(2), file(1)).unwrap();
        assert_eq!(
            copies.read(id(1)).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        // Mauvaise clé.
        fs::write(file(1), &original).unwrap();
        let other = EncryptedCopies::new(
            dir.path().join("waiting-copies"),
            &Zeroizing::new([8_u8; 32]),
        );
        assert_eq!(
            other.read(id(1)).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(copies.read(id(1)).unwrap(), content);
    }

    #[test]
    fn lists_and_removes_copies() {
        let dir = tempfile::tempdir().unwrap();
        let copies = copies(dir.path());
        assert_eq!(copies.stored().unwrap(), [], "pas encore de dossier");
        let path = source(dir.path(), b"contenu");
        copies.store(id(2), &path).unwrap();
        copies.store(id(1), &path).unwrap();
        // Copie interrompue par un arrêt brutal.
        fs::write(copies.path(id(3), PARTIAL_EXTENSION), b"partiel").unwrap();

        assert_eq!(copies.stored().unwrap(), [id(1), id(2), id(3)]);
        assert!(copies.remove(id(3)).unwrap());
        assert!(copies.remove(id(1)).unwrap());
        assert!(!copies.remove(id(1)).unwrap());
        assert_eq!(copies.stored().unwrap(), [id(2)]);
        assert_eq!(
            copies.read(id(1)).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn leaves_no_partial_copy_when_the_source_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let copies = copies(dir.path());

        assert!(copies.store(id(1), &dir.path().join("absent.pdf")).is_err());

        assert_eq!(copies.stored().unwrap(), []);
    }
}
