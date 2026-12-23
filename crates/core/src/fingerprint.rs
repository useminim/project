//! Empreinte SHA-256 d'un contenu (D-33), commune aux documents reçus et aux
//! opérations du journal.

use std::fmt;
use std::str::FromStr;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Empreinte SHA-256 du contenu d'un fichier (D-33), écrite en 64 caractères
/// hexadécimaux minuscules, comme `sha256sum` ou `Get-FileHash`. Elle ne
/// révèle rien du contenu : elle peut apparaître dans les logs.
///
/// Elle sert à repérer un document déjà reçu et à vérifier, avant d'annuler
/// une opération, que le fichier produit n'a pas changé.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(type = "string"))]
pub struct Fingerprint([u8; 32]);

/// Empreinte mal écrite.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("une empreinte s'écrit avec 64 caractères hexadécimaux minuscules")]
pub struct FingerprintError;

impl Fingerprint {
    /// Empreinte à partir de ses 32 octets.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Les 32 octets de l'empreinte.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Empreinte d'un contenu en mémoire.
    #[must_use]
    pub fn of(content: &[u8]) -> Self {
        use sha2::{Digest as _, Sha256};
        Self(Sha256::digest(content).into())
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Fingerprint({self})")
    }
}

impl FromStr for Fingerprint {
    type Err = FingerprintError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let digits = s.as_bytes();
        if digits.len() != 64 {
            return Err(FingerprintError);
        }
        let mut bytes = [0_u8; 32];
        let (pairs, _) = digits.as_chunks::<2>();
        for (byte, &[high, low]) in bytes.iter_mut().zip(pairs) {
            let high = hex_value(high).ok_or(FingerprintError)?;
            let low = hex_value(low).ok_or(FingerprintError)?;
            *byte = (high << 4) | low;
        }
        Ok(Self(bytes))
    }
}

const fn hex_value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

impl Serialize for Fingerprint {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Fingerprint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn writes_the_fingerprint_in_lowercase_hexadecimal() {
        let fingerprint = Fingerprint::from_bytes([0xab; 32]);
        let text = fingerprint.to_string();

        assert_eq!(text, "ab".repeat(32));
        assert_eq!(text.parse::<Fingerprint>(), Ok(fingerprint));
        assert_eq!(
            serde_json::to_value(fingerprint).unwrap(),
            json!("ab".repeat(32))
        );
        assert_eq!(fingerprint.as_bytes(), &[0xab; 32]);
    }

    #[test]
    fn computes_the_sha256_of_a_content() {
        // Empreinte connue de la chaîne vide.
        assert_eq!(
            Fingerprint::of(b"").to_string(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn rejects_a_malformed_fingerprint() {
        let invalid = [
            String::new(),
            "a".repeat(63),
            "a".repeat(65),
            "ab".repeat(31),
            "AB".repeat(32),
            "zz".repeat(32),
        ];
        for text in invalid {
            assert_eq!(text.parse::<Fingerprint>(), Err(FingerprintError), "{text}");
        }
        assert!(serde_json::from_value::<Fingerprint>(json!("abc")).is_err());
    }

    #[test]
    fn shows_the_fingerprint_in_debug_output() {
        let fingerprint = Fingerprint::from_bytes([0x01; 32]);

        assert_eq!(
            format!("{fingerprint:?}"),
            format!("Fingerprint({})", "01".repeat(32))
        );
    }
}
