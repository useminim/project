import type { TFunction } from "i18next";
import { useCallback, useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  applyWorkflowToDocument,
  listWaitingDocuments,
  listWorkflows,
  onWaitingZoneChanged,
  previewWaitingDocument,
  processDocumentAgain,
  removeFromWaitingZone,
} from "../api";
import type { FileOutcome } from "../bindings/FileOutcome";
import type { WaitingItem } from "../bindings/WaitingItem";
import type { Workflow } from "../bindings/Workflow";
import type { WorkflowId } from "../bindings/WorkflowId";
import { Button } from "../components/Button";
import { EmptyState } from "../components/EmptyState";
import { Spinner } from "../components/Spinner";
import { useUiStore } from "../state/ui";
import { useWizardStore } from "../state/wizard";
import { draftFromDocument } from "../workflows/wizard/draft";

function formatDate(date: string, language: string): string {
  return new Intl.DateTimeFormat(language, { dateStyle: "long" }).format(new Date(date));
}

/** Pourquoi le document attend, en langage courant. */
function reasonText(
  item: WaitingItem,
  workflowName: (id: WorkflowId) => string,
  t: TFunction,
  language: string,
) {
  const { reason } = item;
  switch (reason.type) {
    case "no_match":
      return t("waitingZone.reason.no_match");
    case "uncertain":
      return t("waitingZone.reason.uncertain", {
        names: reason.candidates.map((id) => `« ${workflowName(id)} »`).join(", "),
      });
    case "action_failed": {
      const workflow = workflowName(reason.workflow_id);
      const action = item.failure?.action;
      if (!action || action === "extract_fields") {
        return t("waitingZone.reason.action_failed_generic", { workflow });
      }
      const code = item.failure?.error ?? "unknown";
      return t("waitingZone.reason.action_failed", {
        action: t(`workflows.wizard.actionTypes.${action}`),
        workflow,
        cause: t(`workflows.trial.failure.${code}` as "workflows.trial.failure.unknown", {
          defaultValue: t("workflows.trial.failure.unknown"),
        }),
      });
    }
    case "already_processed":
      return item.original
        ? t("waitingZone.reason.already_processed", {
            date: formatDate(item.original.processed_at, language),
            workflow: workflowName(item.original.workflow_id),
          })
        : t("waitingZone.reason.already_processed_generic");
    case "changed_during_processing":
      return t("waitingZone.reason.changed_during_processing");
  }
}

const outcomeKeys = {
  processed: "waitingZone.outcome.processed",
  waiting: "waitingZone.outcome.waiting",
  missing: "waitingZone.outcome.missing",
} as const;

function outcomeKey(outcome: FileOutcome) {
  return outcome.kind === "processed" || outcome.kind === "waiting" || outcome.kind === "missing"
    ? outcomeKeys[outcome.kind]
    : "waitingZone.actionFailed";
}

function Preview({ item }: { item: WaitingItem }) {
  const { t } = useTranslation();
  const [source, setSource] = useState<string | null | undefined>(undefined);
  const { id, kind, name } = item.document;

  useEffect(() => {
    let active = true;
    previewWaitingDocument(id, kind)
      .then((url) => active && setSource(url))
      .catch(() => active && setSource(null));
    return () => {
      active = false;
    };
  }, [id, kind]);

  if (source === undefined) {
    return (
      <div className="waiting-item__preview">
        <Spinner />
      </div>
    );
  }
  return (
    <div className="waiting-item__preview">
      {source ? (
        <img src={source} alt={t("waitingZone.previewAlt", { name })} />
      ) : (
        <span className="waiting-item__no-preview">{t("waitingZone.noPreview")}</span>
      )}
    </div>
  );
}

interface ItemProps {
  item: WaitingItem;
  workflows: Workflow[];
  workflowName: (id: WorkflowId) => string;
  onDone: () => void;
}

function WaitingDocument({ item, workflows, workflowName, onDone }: ItemProps) {
  const { t, i18n } = useTranslation();
  const selectId = useId();
  const showToast = useUiStore((state) => state.showToast);
  const navigate = useUiStore((state) => state.navigate);
  const startWizard = useWizardStore((state) => state.start);
  const [chosen, setChosen] = useState<WorkflowId | "">(workflows[0]?.id ?? "");
  const [busy, setBusy] = useState(false);
  const { reason } = item;
  const id = item.document.id;

  const run = (action: () => Promise<FileOutcome | undefined>) => {
    setBusy(true);
    action()
      .then((outcome) =>
        showToast(
          outcome && outcome.kind !== "processed" ? "info" : "success",
          outcome ? outcomeKey(outcome) : "waitingZone.outcome.removed",
        ),
      )
      .catch(() => showToast("error", "waitingZone.actionFailed"))
      .finally(() => {
        setBusy(false);
        onDone();
      });
  };

  const candidates = reason.type === "uncertain" ? reason.candidates : [];

  return (
    <li className="waiting-item">
      <Preview item={item} />
      <div className="waiting-item__body">
        <h2 className="waiting-item__name">{item.document.name}</h2>
        <p className="waiting-item__meta">
          {t("waitingZone.receivedOn", { date: formatDate(item.entered_at, i18n.language) })}
        </p>
        <p className="waiting-item__reason">{reasonText(item, workflowName, t, i18n.language)}</p>
        {!item.file_present && (
          <p className="waiting-item__warning" role="status">
            {t("waitingZone.fileMissing")}
          </p>
        )}
        <div className="waiting-item__actions">
          {item.file_present &&
            candidates.map((candidate) => (
              <Button
                key={candidate}
                variant="primary"
                disabled={busy}
                onClick={() => run(() => applyWorkflowToDocument(id, candidate))}
              >
                {t("waitingZone.applyNamed", { name: workflowName(candidate) })}
              </Button>
            ))}
          {item.file_present && reason.type === "already_processed" && (
            <Button
              variant="primary"
              disabled={busy}
              onClick={() => run(() => processDocumentAgain(id))}
            >
              {t("waitingZone.processAnyway")}
            </Button>
          )}
          {item.file_present && reason.type === "changed_during_processing" && (
            <Button
              variant="primary"
              disabled={busy}
              onClick={() => run(() => processDocumentAgain(id))}
            >
              {t("waitingZone.processAgain")}
            </Button>
          )}
          {item.file_present && candidates.length === 0 && workflows.length > 0 && (
            <span className="waiting-item__apply">
              <label htmlFor={selectId} className="visually-hidden">
                {t("waitingZone.chooseWorkflow")}
              </label>
              <select
                id={selectId}
                value={chosen}
                disabled={busy}
                onChange={(event) => setChosen(event.target.value as WorkflowId)}
              >
                {workflows.map((workflow) => (
                  <option key={workflow.id} value={workflow.id}>
                    {workflow.name}
                  </option>
                ))}
              </select>
              <Button
                variant={reason.type === "no_match" ? "primary" : "secondary"}
                disabled={busy || chosen === ""}
                onClick={() => chosen !== "" && run(() => applyWorkflowToDocument(id, chosen))}
              >
                {t("waitingZone.apply")}
              </Button>
            </span>
          )}
          <Button
            disabled={busy}
            onClick={() => {
              startWizard({
                mode: "create",
                draft: draftFromDocument(item.document.name),
                nameEdited: false,
              });
              navigate("workflows");
            }}
          >
            {t("waitingZone.createWorkflow")}
          </Button>
          <Button
            disabled={busy}
            onClick={() =>
              run(async () => {
                await removeFromWaitingZone(id);
                return undefined;
              })
            }
          >
            {t("waitingZone.remove")}
          </Button>
        </div>
      </div>
    </li>
  );
}

/** Zone d'attente : chaque document non traité, ce qui l'explique, et les décisions possibles. */
export function WaitingZoneScreen() {
  const { t } = useTranslation();
  const [items, setItems] = useState<WaitingItem[] | null>(null);
  const [workflows, setWorkflows] = useState<Workflow[]>([]);

  const refresh = useCallback(() => {
    Promise.all([listWaitingDocuments(), listWorkflows()])
      .then(([waiting, all]) => {
        setItems(waiting);
        setWorkflows(all);
      })
      .catch(() => setItems([]));
  }, []);

  useEffect(() => {
    refresh();
    const unlisten = onWaitingZoneChanged(refresh).catch(() => null);
    return () => {
      unlisten.then((stop) => stop?.()).catch(() => {});
    };
  }, [refresh]);

  const workflowName = (id: WorkflowId) =>
    workflows.find((workflow) => workflow.id === id)?.name ?? t("waitingZone.unknownWorkflow");

  return (
    <section className="section" aria-labelledby="section-title">
      <h1 id="section-title" className="section__title">
        {t("waitingZone.title")}
      </h1>
      {items === null ? (
        <Spinner />
      ) : items.length === 0 ? (
        <EmptyState
          title={t("waitingZone.empty.title")}
          description={t("waitingZone.empty.description")}
        />
      ) : (
        <>
          <p className="section__help">{t("waitingZone.intro")}</p>
          <ul className="waiting-list">
            {items.map((item) => (
              <WaitingDocument
                key={item.document.id}
                item={item}
                workflows={workflows}
                workflowName={workflowName}
                onDone={refresh}
              />
            ))}
          </ul>
        </>
      )}
    </section>
  );
}
