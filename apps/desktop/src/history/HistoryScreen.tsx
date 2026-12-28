import { useCallback, useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  listExecutions,
  listWorkflows,
  onHistoryChanged,
  toCommandError,
  undoExecution,
} from "../api";
import type { ExecutionStatus } from "../bindings/ExecutionStatus";
import type { HistoryEntry } from "../bindings/HistoryEntry";
import type { Workflow } from "../bindings/Workflow";
import type { WorkflowId } from "../bindings/WorkflowId";
import { Button } from "../components/Button";
import { EmptyState } from "../components/EmptyState";
import { Spinner } from "../components/Spinner";
import { useUiStore } from "../state/ui";

const pageSize = 50;
const periods = { week: 7, month: 30, all: null } as const;
type Period = keyof typeof periods;
const statuses = [
  "success",
  "failed",
  "sent_to_waiting_zone",
  "undone",
] as const satisfies readonly ExecutionStatus[];

interface Filters {
  period: Period;
  workflow: WorkflowId | "";
  status: ExecutionStatus | "";
}

function queryOf(filters: Filters, offset: number) {
  const days = periods[filters.period];
  return {
    workflow_id: filters.workflow === "" ? null : filters.workflow,
    status: filters.status === "" ? null : filters.status,
    started_from: days === null ? null : new Date(Date.now() - days * 86_400_000).toISOString(),
    started_before: null,
    limit: pageSize,
    offset,
  };
}

function formatDateTime(date: string, language: string) {
  return new Intl.DateTimeFormat(language, { dateStyle: "medium", timeStyle: "short" }).format(
    new Date(date),
  );
}

function Execution({
  entry,
  workflowName,
  onUndone,
}: {
  entry: HistoryEntry;
  workflowName: (id: WorkflowId) => string;
  onUndone: () => void;
}) {
  const { t, i18n } = useTranslation();
  const showToast = useUiStore((state) => state.showToast);
  const [busy, setBusy] = useState(false);
  const actionName = (kind: HistoryEntry["actions"][number]["kind"]) =>
    kind === "extract_fields" ? kind : t(`workflows.wizard.actionTypes.${kind}`);

  const undo = () => {
    setBusy(true);
    undoExecution(entry.id)
      .then(() => showToast("success", "history.undone"))
      .catch((reason) => {
        const error = toCommandError(reason);
        if (error.code === "undo_refused" && error.details && "reason" in error.details) {
          showToast("error", `history.undoRefused.${error.details.reason}`);
        } else {
          showToast("error", "history.undoFailed");
        }
      })
      .finally(() => {
        setBusy(false);
        onUndone();
      });
  };

  return (
    <li className="history-item">
      <div className="history-item__main">
        <p className="history-item__title">{entry.document_name ?? t("history.trial")}</p>
        <p className="history-item__meta">
          {formatDateTime(entry.started_at, i18n.language)} · {workflowName(entry.workflow_id)} ·{" "}
          <span className={`history-item__status history-item__status--${entry.status}`}>
            {t(`history.status.${entry.status}`)}
          </span>
        </p>
        {entry.undone_at && (
          <p className="history-item__meta">
            {t("history.undoneOn", { date: formatDateTime(entry.undone_at, i18n.language) })}
          </p>
        )}
        {entry.error && (
          <p className="history-item__error">
            {t("history.error.failed", {
              cause: t(
                `workflows.trial.failure.${entry.error}` as "workflows.trial.failure.unknown",
                {
                  defaultValue: t("workflows.trial.failure.unknown"),
                },
              ),
            })}
          </p>
        )}
        <details className="history-item__details">
          <summary>{t("history.details")}</summary>
          <ul>
            {entry.actions.map((action, index) => (
              // L'ordre des actions est fixe : l'index identifie l'action.
              // biome-ignore lint/suspicious/noArrayIndexKey: liste figée, jamais réordonnée
              <li key={index}>
                {t("history.duration", {
                  action: actionName(action.kind),
                  duration: action.duration_ms,
                })}
                {" — "}
                {t(`history.actionStatus.${action.status}`)}
                {action.files > 0 && ` · ${t("history.files", { count: action.files })}`}
              </li>
            ))}
          </ul>
        </details>
      </div>
      {entry.undoable && (
        <Button disabled={busy} onClick={undo}>
          {t("history.undo")}
        </Button>
      )}
    </li>
  );
}

/** Historique : ce que minim a fait, filtrable, et l'annulation d'une exécution. */
export function HistoryScreen() {
  const { t } = useTranslation();
  const periodId = useId();
  const workflowId = useId();
  const statusId = useId();
  const [filters, setFilters] = useState<Filters>({ period: "month", workflow: "", status: "" });
  const [entries, setEntries] = useState<HistoryEntry[] | null>(null);
  const [complete, setComplete] = useState(false);
  const [workflows, setWorkflows] = useState<Workflow[]>([]);

  const load = useCallback((current: Filters) => {
    listExecutions(queryOf(current, 0))
      .then((page) => {
        setEntries(page);
        setComplete(page.length < pageSize);
      })
      .catch(() => setEntries([]));
  }, []);

  useEffect(() => {
    listWorkflows()
      .then(setWorkflows)
      .catch(() => {});
  }, []);

  useEffect(() => {
    load(filters);
    const unlisten = onHistoryChanged(() => load(filters)).catch(() => null);
    return () => {
      unlisten.then((stop) => stop?.()).catch(() => {});
    };
  }, [filters, load]);

  const more = () => {
    listExecutions(queryOf(filters, entries?.length ?? 0))
      .then((page) => {
        setEntries((previous) => [...(previous ?? []), ...page]);
        setComplete(page.length < pageSize);
      })
      .catch(() => {});
  };

  const workflowName = (id: WorkflowId) =>
    workflows.find((workflow) => workflow.id === id)?.name ?? t("history.unknownWorkflow");

  return (
    <section className="section" aria-labelledby="section-title">
      <h1 id="section-title" className="section__title">
        {t("history.title")}
      </h1>
      <fieldset className="history-filters">
        <legend className="visually-hidden">{t("history.filters")}</legend>
        <label htmlFor={periodId}>{t("history.period.label")}</label>
        <select
          id={periodId}
          value={filters.period}
          onChange={(event) => setFilters({ ...filters, period: event.target.value as Period })}
        >
          {(Object.keys(periods) as Period[]).map((period) => (
            <option key={period} value={period}>
              {t(`history.period.${period}`)}
            </option>
          ))}
        </select>
        <label htmlFor={workflowId}>{t("history.workflow.label")}</label>
        <select
          id={workflowId}
          value={filters.workflow}
          onChange={(event) =>
            setFilters({ ...filters, workflow: event.target.value as WorkflowId | "" })
          }
        >
          <option value="">{t("history.workflow.all")}</option>
          {workflows.map((workflow) => (
            <option key={workflow.id} value={workflow.id}>
              {workflow.name}
            </option>
          ))}
        </select>
        <label htmlFor={statusId}>{t("history.status.label")}</label>
        <select
          id={statusId}
          value={filters.status}
          onChange={(event) =>
            setFilters({ ...filters, status: event.target.value as ExecutionStatus | "" })
          }
        >
          <option value="">{t("history.status.all")}</option>
          {statuses.map((status) => (
            <option key={status} value={status}>
              {t(`history.status.${status}`)}
            </option>
          ))}
        </select>
      </fieldset>
      {entries === null ? (
        <Spinner />
      ) : entries.length === 0 ? (
        filters.period === "all" && filters.workflow === "" && filters.status === "" ? (
          <EmptyState
            title={t("history.empty.title")}
            description={t("history.empty.description")}
          />
        ) : (
          <p className="section__help">{t("history.noResults")}</p>
        )
      ) : (
        <>
          <ul className="history-list">
            {entries.map((entry) => (
              <Execution
                key={entry.id}
                entry={entry}
                workflowName={workflowName}
                onUndone={() => load(filters)}
              />
            ))}
          </ul>
          {!complete && <Button onClick={more}>{t("history.more")}</Button>}
        </>
      )}
    </section>
  );
}
