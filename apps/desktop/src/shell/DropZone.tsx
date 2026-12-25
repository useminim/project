import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ingestPaths, onFileDrop, onIngestionFinished, onIngestionProgress } from "../api";
import { useIngestionStore } from "../state/ingestion";
import { useUiStore } from "../state/ui";

/**
 * Reçoit les fichiers et dossiers déposés n'importe où dans la fenêtre et les
 * envoie à la file de traitement. Une surcouche s'affiche pendant le survol.
 * Suit aussi l'avancement de chaque lot (dépôts, reprise au démarrage).
 */
export function DropZone() {
  const { t } = useTranslation();
  const [hovering, setHovering] = useState(false);

  useEffect(() => {
    const { started, progressed, finished } = useIngestionStore.getState();
    const subscriptions = [
      onFileDrop({
        onHover: setHovering,
        onDrop: (paths) => {
          ingestPaths(paths)
            .then(started)
            .catch(() => useUiStore.getState().showToast("error", "ingestion.dropFailed"));
        },
      }),
      onIngestionProgress(progressed),
      onIngestionFinished(finished),
    ];
    // Hors de Tauri (tests, aperçu dans un navigateur), les abonnements
    // échouent : l'interface reste utilisable sans dépôt de fichiers.
    const unlisteners = subscriptions.map((subscription) => subscription.catch(() => null));
    return () => {
      for (const unlistener of unlisteners) {
        unlistener.then((unlisten) => unlisten?.()).catch(() => {});
      }
    };
  }, []);

  if (!hovering) {
    return null;
  }
  return (
    <div className="drop-overlay" role="status" aria-live="polite">
      <div className="drop-overlay__card">
        <p className="drop-overlay__title">{t("ingestion.dropTitle")}</p>
        <p className="drop-overlay__hint">{t("ingestion.dropHint")}</p>
      </div>
    </div>
  );
}
