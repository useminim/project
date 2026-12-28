-- Réglages de l'application (durée de conservation du journal…), une ligne
-- par réglage. Toute la base est chiffrée par SQLCipher (D-31).

CREATE TABLE settings (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
) STRICT;
