// Réception de fichiers : envoi d'un lot à la file de traitement
// (`src-tauri/src/commands/ingestion.rs`), annulation, et abonnement à
// l'avancement et au résumé de chaque lot.

import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { IngestionProgress } from "../bindings/IngestionProgress";
import type { IngestionSummary } from "../bindings/IngestionSummary";
import { invokeCommand } from "./invoke";

/** Nom de l'événement émis après chaque fichier d'un lot. */
export const INGESTION_PROGRESS = "ingestion_progress";

/** Nom de l'événement émis à la fin d'un lot. */
export const INGESTION_FINISHED = "ingestion_finished";

/**
 * Envoie des fichiers à la file de traitement et renvoie le numéro du lot.
 * Erreur `validation_failed` si la liste est vide ou dépasse la limite.
 */
export function ingestPaths(paths: string[]): Promise<number> {
  return invokeCommand<number>("ingest_paths", { paths });
}

/** Annule un lot : les fichiers pas encore traités sont écartés, sans être touchés. */
export function cancelIngestion(batch: number): Promise<void> {
  return invokeCommand<void>("cancel_ingestion", { batch });
}

/** Appelle `onProgress` après chaque fichier ; renvoie la fonction de désabonnement. */
export function onIngestionProgress(
  onProgress: (progress: IngestionProgress) => void,
): Promise<UnlistenFn> {
  return listen<IngestionProgress>(INGESTION_PROGRESS, (event) => onProgress(event.payload));
}

/** Appelle `onFinished` à la fin de chaque lot ; renvoie la fonction de désabonnement. */
export function onIngestionFinished(
  onFinished: (summary: IngestionSummary) => void,
): Promise<UnlistenFn> {
  return listen<IngestionSummary>(INGESTION_FINISHED, (event) => onFinished(event.payload));
}
