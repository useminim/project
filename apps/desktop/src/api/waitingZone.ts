// Zone d'attente : une fonction typée par commande Tauri
// (`src-tauri/src/commands/waiting_zone.rs`), et l'abonnement à l'événement
// émis après chaque changement.

import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { DocumentId } from "../bindings/DocumentId";
import type { DocumentKind } from "../bindings/DocumentKind";
import type { FileOutcome } from "../bindings/FileOutcome";
import type { WaitingItem } from "../bindings/WaitingItem";
import type { WorkflowId } from "../bindings/WorkflowId";
import { invokeCommand } from "./invoke";

/** Nom de l'événement émis quand la zone d'attente change. */
export const WAITING_ZONE_CHANGED = "waiting_zone_changed";

/** Documents en attente, du plus ancien au plus récent. */
export function listWaitingDocuments(): Promise<WaitingItem[]> {
  return invokeCommand<WaitingItem[]>("list_waiting_documents");
}

/** Applique un workflow choisi au document, que son déclencheur le reconnaisse ou non. */
export function applyWorkflowToDocument(
  id: DocumentId,
  workflowId: WorkflowId,
): Promise<FileOutcome> {
  return invokeCommand<FileOutcome>("apply_workflow_to_document", { id, workflowId });
}

/** Traite de nouveau le document par ses workflows (« Traiter quand même »). */
export function processDocumentAgain(id: DocumentId): Promise<FileOutcome> {
  return invokeCommand<FileOutcome>("process_document_again", { id });
}

/** Retire le document de la liste ; le fichier de l'utilisateur n'est pas touché. */
export function removeFromWaitingZone(id: DocumentId): Promise<void> {
  return invokeCommand<void>("remove_from_waiting_zone", { id });
}

/** Type d'image de l'aperçu, selon le format du document. */
function previewMime(kind: DocumentKind): string | null {
  switch (kind) {
    case "pdf":
    case "png":
      return "image/png";
    case "jpeg":
      return "image/jpeg";
    default:
      return null;
  }
}

/** Octets en base 64, par morceaux (un gros tableau dépasserait la pile). */
function toBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunk = 0x8000;
  for (let start = 0; start < bytes.length; start += chunk) {
    binary += String.fromCharCode(...bytes.subarray(start, start + chunk));
  }
  return btoa(binary);
}

/**
 * Aperçu du document en `data:` URL (la CSP n'autorise que `self` et `data:`
 * pour les images), ou `null` s'il n'y en a pas.
 */
export async function previewWaitingDocument(
  id: DocumentId,
  kind: DocumentKind,
): Promise<string | null> {
  const mime = previewMime(kind);
  if (!mime) {
    return null;
  }
  const data = await invokeCommand<ArrayBuffer>("preview_waiting_document", { id });
  const bytes = new Uint8Array(data);
  return bytes.length === 0 ? null : `data:${mime};base64,${toBase64(bytes)}`;
}

/** Appelle `onChange` après chaque changement de la zone d'attente ; renvoie la fonction de désabonnement. */
export function onWaitingZoneChanged(onChange: () => void): Promise<UnlistenFn> {
  return listen(WAITING_ZONE_CHANGED, () => onChange());
}
