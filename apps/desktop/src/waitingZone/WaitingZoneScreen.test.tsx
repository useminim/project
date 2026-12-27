import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import type { WaitingItem } from "../bindings/WaitingItem";
import type { Workflow } from "../bindings/Workflow";
import { useUiStore } from "../state/ui";
import { useWizardStore } from "../state/wizard";
import { draftFromDocument } from "../workflows/wizard/draft";
import { WaitingZoneScreen } from "./WaitingZoneScreen";

afterEach(() => {
  clearMocks();
});

const invoices = "wf_01J8ZK3V9Q4X7M2N5P6R8T0W1Y";
const letters = "wf_01J8ZK4A2B3C4D5E6F7G8H9J0K";

function workflow(id: string, name: string, priority: number): Workflow {
  return {
    schema_version: 1,
    id,
    name,
    enabled: true,
    priority,
    continue_on_match: false,
    trigger: { match: "all", conditions: [], source: "manual" },
    actions: [],
    version: 1,
    owner: { kind: "user", id: "usr_00000000000000000000000000" },
    created_at: "2026-10-30T09:00:00Z",
    updated_at: "2026-10-30T09:00:00Z",
  } as Workflow;
}

function item(
  n: number,
  name: string,
  reason: WaitingItem["reason"],
  extra: Partial<WaitingItem> = {},
): WaitingItem {
  return {
    document: {
      id: `doc_01J8ZK3V9Q4X7M2N5P6R8T0W${n}A`,
      name,
      original_name: name,
      size: 1024,
      kind: "pdf",
      origin: { type: "manual" },
      received_at: "2026-12-20T10:00:00Z",
      status: "waiting",
    },
    reason,
    entered_at: "2026-12-20T10:00:00Z",
    file_present: true,
    ...extra,
  };
}

/** Répond aux commandes et enregistre celles qui modifient la zone. */
function backend(items: WaitingItem[], preview: ArrayBuffer = new ArrayBuffer(0)) {
  const calls: Array<{ command: string; args: unknown }> = [];
  mockIPC((command, args) => {
    switch (command) {
      case "list_waiting_documents":
        return items;
      case "list_workflows":
        return [workflow(invoices, "Factures", 10), workflow(letters, "Courriers", 20)];
      case "preview_waiting_document":
        return preview;
      default:
        if (command.startsWith("plugin:")) {
          return null;
        }
        calls.push({ command, args });
        return command === "remove_from_waiting_zone" ? null : { kind: "processed" };
    }
  });
  return calls;
}

describe("WaitingZoneScreen", () => {
  it("says so when nothing waits", async () => {
    backend([]);
    render(<WaitingZoneScreen />);

    expect(await screen.findByText("Aucun document en attente")).toBeTruthy();
  });

  it("explains each reason in plain words", async () => {
    backend([
      item(1, "courrier.pdf", { type: "no_match" }),
      item(2, "scan.pdf", { type: "uncertain", candidates: [invoices, letters] }),
      item(
        3,
        "facture.pdf",
        { type: "action_failed", workflow_id: invoices, run_id: "run_01J8ZK3V9Q4X7M2N5P6R8T0W1Y" },
        { failure: { action: "move", error: "destination_missing" } },
      ),
      item(
        4,
        "facture (2).pdf",
        { type: "already_processed", original_id: "doc_01J8ZK3V9Q4X7M2N5P6R8T0W9Z" },
        {
          original: { workflow_id: invoices, processed_at: "2026-12-01T09:00:00Z" },
          file_present: false,
        },
      ),
    ]);
    render(<WaitingZoneScreen />);

    expect(await screen.findByText("Aucun workflow ne reconnaît ce document.")).toBeTruthy();
    expect(
      screen.getByText("Plusieurs workflows pourraient convenir : « Factures », « Courriers »."),
    ).toBeTruthy();
    expect(screen.getByText(/L'action « Déplacer » de « Factures » a échoué/)).toBeTruthy();
    expect(screen.getByText("Déjà traité le 1 décembre 2026 par « Factures ».")).toBeTruthy();
    expect(screen.getByText(/minim en garde une copie chiffrée/)).toBeTruthy();
  });

  it("applies a suggested workflow in one click", async () => {
    const calls = backend([
      item(1, "scan.pdf", { type: "uncertain", candidates: [invoices, letters] }),
    ]);
    render(<WaitingZoneScreen />);

    await userEvent.click(await screen.findByRole("button", { name: "Appliquer « Courriers »" }));

    await waitFor(() =>
      expect(calls).toEqual([
        {
          command: "apply_workflow_to_document",
          args: { id: "doc_01J8ZK3V9Q4X7M2N5P6R8T0W1A", workflowId: letters },
        },
      ]),
    );
    expect(useUiStore.getState().toasts[0]?.messageKey).toBe("waitingZone.outcome.processed");
  });

  it("applies a chosen workflow to a document nobody recognized", async () => {
    const calls = backend([item(1, "courrier.pdf", { type: "no_match" })]);
    render(<WaitingZoneScreen />);

    await userEvent.selectOptions(
      await screen.findByLabelText("Workflow à appliquer"),
      "Courriers",
    );
    await userEvent.click(screen.getByRole("button", { name: "Appliquer" }));

    await waitFor(() =>
      expect(calls).toEqual([
        {
          command: "apply_workflow_to_document",
          args: { id: "doc_01J8ZK3V9Q4X7M2N5P6R8T0W1A", workflowId: letters },
        },
      ]),
    );
  });

  it("processes a duplicate anyway, or removes it from the list", async () => {
    const calls = backend([
      item(1, "facture (2).pdf", {
        type: "already_processed",
        original_id: "doc_01J8ZK3V9Q4X7M2N5P6R8T0W9Z",
      }),
    ]);
    render(<WaitingZoneScreen />);

    await userEvent.click(await screen.findByRole("button", { name: "Traiter quand même" }));
    await userEvent.click(screen.getByRole("button", { name: "Retirer de la liste" }));

    await waitFor(() =>
      expect(calls.map((call) => call.command)).toEqual([
        "process_document_again",
        "remove_from_waiting_zone",
      ]),
    );
    expect(useUiStore.getState().toasts.map((toast) => toast.messageKey)).toContain(
      "waitingZone.outcome.removed",
    );
  });

  it("starts a workflow from the document in the wizard", async () => {
    backend([item(1, "Facture_2026-03.pdf", { type: "no_match" })]);
    render(<WaitingZoneScreen />);

    await userEvent.click(
      await screen.findByRole("button", { name: "Créer un workflow à partir de ce document" }),
    );

    expect(useUiStore.getState().section).toBe("workflows");
    expect(useWizardStore.getState().session?.draft.trigger.conditions).toEqual([
      { type: "file_name_contains", value: "Facture", case_sensitive: false },
      { type: "file_extension_is", values: ["pdf"] },
    ]);
  });

  it("shows the preview, or says there is none", async () => {
    backend(
      [item(1, "courrier.pdf", { type: "no_match" })],
      new Uint8Array([137, 80, 78, 71]).buffer,
    );
    const { unmount } = render(<WaitingZoneScreen />);

    const image = await screen.findByRole("img", { name: "Aperçu de courrier.pdf" });
    expect(image.getAttribute("src")).toBe("data:image/png;base64,iVBORw==");
    unmount();

    clearMocks();
    backend([item(1, "courrier.pdf", { type: "no_match" })]);
    render(<WaitingZoneScreen />);
    expect(await screen.findByText("Pas d'aperçu")).toBeTruthy();
  });
});

describe("draftFromDocument", () => {
  it("proposes the first word of the name and the file type", () => {
    expect(draftFromDocument("2026-03_Relevé bancaire.PDF").trigger.conditions).toEqual([
      { type: "file_name_contains", value: "Relevé", case_sensitive: false },
      { type: "file_extension_is", values: ["pdf"] },
    ]);
    expect(draftFromDocument("x.zip").trigger.conditions).toEqual([
      { type: "file_name_contains", value: "", case_sensitive: false },
    ]);
  });
});
