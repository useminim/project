import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { cancelIngestion } from "../api";
import type { IngestionSummary } from "../bindings/IngestionSummary";
import { Button } from "../components/Button";
import { useIngestionStore } from "../state/ingestion";
import { useUiStore } from "../state/ui";

/** Compteurs du résumé, dans l'ordre d'affichage. */
const counters = [
  "processed",
  "waiting",
  "already_in_progress",
  "too_large",
  "missing",
  "cancelled",
  "failed",
  "over_limit",
] as const satisfies ReadonlyArray<keyof IngestionSummary>;

/** Lignes du résumé : seulement ce qui s'est produit. */
function summaryLines(
  summary: IngestionSummary,
  t: TFunction,
): Array<{ key: string; text: string }> {
  const lines: Array<{ key: string; text: string }> = counters
    .filter((counter) => summary[counter] > 0)
    .map((counter) => ({
      key: counter,
      text: t(`ingestion.summary.${counter}`, { count: summary[counter] }),
    }));
  if (summary.unsupported > 0) {
    const extensions = summary.unsupported_extensions.map((extension) => `.${extension}`);
    lines.splice(Math.min(2, lines.length), 0, {
      key: "unsupported",
      text:
        extensions.length > 0
          ? t("ingestion.summary.unsupported_extensions", {
              count: summary.unsupported,
              extensions: extensions.join(", "),
            })
          : t("ingestion.summary.unsupported", { count: summary.unsupported }),
    });
  }
  return lines;
}

/**
 * Avancement du lot en cours, puis résumé du dernier lot terminé, en bas de
 * la fenêtre.
 */
export function IngestionPanel() {
  const { t } = useTranslation();
  const current = useIngestionStore((state) => state.current);
  const summary = useIngestionStore((state) => state.summary);
  const dismissSummary = useIngestionStore((state) => state.dismissSummary);
  const navigate = useUiStore((state) => state.navigate);

  if (current) {
    return (
      <section className="ingestion-panel" aria-label={t("ingestion.summaryTitle")}>
        <p className="ingestion-panel__title" role="status">
          {current.total === 0
            ? t("ingestion.preparing")
            : t("ingestion.progress", { done: current.done, total: current.total })}
        </p>
        <progress
          className="ingestion-panel__bar"
          value={current.done}
          max={Math.max(current.total, 1)}
        />
        <div className="ingestion-panel__actions">
          <Button onClick={() => cancelIngestion(current.batch).catch(() => {})}>
            {t("ingestion.cancel")}
          </Button>
        </div>
      </section>
    );
  }
  if (!summary) {
    return null;
  }
  const lines = summaryLines(summary, t);
  return (
    <section className="ingestion-panel" aria-label={t("ingestion.summaryTitle")}>
      <h2 className="ingestion-panel__title">{t("ingestion.summaryTitle")}</h2>
      {lines.length === 0 ? (
        <p>{t("ingestion.nothing")}</p>
      ) : (
        <ul className="ingestion-panel__lines">
          {lines.map((line) => (
            <li key={line.key}>{line.text}</li>
          ))}
        </ul>
      )}
      <div className="ingestion-panel__actions">
        {summary.waiting > 0 && (
          <Button
            variant="primary"
            onClick={() => {
              navigate("waitingZone");
              dismissSummary();
            }}
          >
            {t("ingestion.openWaitingZone")}
          </Button>
        )}
        <Button onClick={dismissSummary}>{t("ingestion.close")}</Button>
      </div>
    </section>
  );
}
