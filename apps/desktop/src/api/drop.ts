// Fichiers et dossiers glissés sur la fenêtre (événements natifs de Tauri,
// qui donnent les vrais chemins). Le glisser-déposer de la liste des
// workflows (@dnd-kit) passe par les événements du pointeur : il n'est pas
// concerné.

import type { UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";

export interface FileDropHandlers {
  /** Des fichiers survolent la fenêtre (`true`), ou ne la survolent plus (`false`). */
  onHover: (hovering: boolean) => void;
  /** Des fichiers ou des dossiers ont été déposés. */
  onDrop: (paths: string[]) => void;
}

/**
 * S'abonne au dépôt de fichiers sur la fenêtre ; renvoie la fonction de
 * désabonnement. La promesse est rejetée hors de Tauri (aucune fenêtre).
 */
export async function onFileDrop({ onHover, onDrop }: FileDropHandlers): Promise<UnlistenFn> {
  return getCurrentWebview().onDragDropEvent((event) => {
    switch (event.payload.type) {
      case "enter":
      case "over":
        onHover(true);
        break;
      case "drop":
        onHover(false);
        if (event.payload.paths.length > 0) {
          onDrop(event.payload.paths);
        }
        break;
      case "leave":
        onHover(false);
        break;
    }
  });
}
