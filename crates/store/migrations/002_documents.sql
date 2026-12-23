-- Documents reçus et zone d'attente. Comme pour le schéma initial, chaque
-- ligne garde l'objet complet en JSON (`body`, forme de minim-core) ; les
-- autres colonnes servent au tri et aux recherches. Pas de clé étrangère entre
-- les deux tables : la zone d'attente se lit seule.

CREATE TABLE documents (
    id TEXT PRIMARY KEY NOT NULL,
    -- Empreinte SHA-256 en hexadécimal, pour repérer un doublon.
    sha256 TEXT NOT NULL,
    status TEXT NOT NULL,
    -- Date de réception en nanosecondes depuis l'époque Unix (UTC), pour trier.
    received_at INTEGER NOT NULL,
    body TEXT NOT NULL
) STRICT;

CREATE INDEX documents_by_hash ON documents (sha256, received_at, id);
CREATE INDEX documents_by_status ON documents (status, received_at, id);

CREATE TABLE waiting_entries (
    document_id TEXT PRIMARY KEY NOT NULL,
    -- Date d'entrée en nanosecondes depuis l'époque Unix (UTC), pour trier.
    entered_at INTEGER NOT NULL,
    body TEXT NOT NULL
) STRICT;

CREATE INDEX waiting_entries_order ON waiting_entries (entered_at, document_id);
