import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import type { HistoryEntry } from "../bindings/HistoryEntry";
import { useUiStore } from "../state/ui";
import { HistoryScreen } from "./HistoryScreen";

afterEach(() => {
  clearMocks();
});

const invoices = "wf_01J8ZK3V9Q4X7M2N5P6R8T0W1Y";

function entry(n: number, extra: Partial<HistoryEntry> = {}): HistoryEntry {
  return {
    id: `run_01J8ZK3V9Q4X7M2N5P6R8T0W${n}A`,
    document_name: `facture-${n}.pdf`,
    workflow_id: invoices,
    status: "success",
    started_at: "2026-12-20T10:00:00Z",
    actions: [
      { kind: "rename", status: "success", duration_ms: 4, files: 1 },
      { kind: "move", status: "success", duration_ms: 12, files: 1 },
    ],
    undoable: true,
    ...extra,
  };
}

/** Répond aux commandes ; `undo` décide de la réponse à l'annulation. */
function backend(pages: HistoryEntry[][], undo: () => unknown = () => null) {
  const queries: unknown[] = [];
  const undone: unknown[] = [];
  mockIPC((command, args) => {
    switch (command) {
      case "list_workflows":
        return [{ id: invoices, name: "Factures" }];
      case "list_executions": {
        const { query } = args as { query: { offset: number } };
        queries.push(query);
        return pages[query.offset === 0 ? 0 : 1] ?? [];
      }
      case "undo_execution":
        undone.push(args);
        return undo();
      default:
        return null;
    }
  });
  return { queries, undone };
}

describe("HistoryScreen", () => {
  it("shows what minim did, with each action in the details", async () => {
    backend([[entry(1, { status: "failed", error: "destination_missing", undoable: false })]]);
    render(<HistoryScreen />);

    expect(await screen.findByText("facture-1.pdf")).toBeTruthy();
    expect(screen.getByText("En échec", { selector: ".history-item__status" })).toBeTruthy();
    expect(screen.getByText(/Échec : /)).toBeTruthy();
    expect(screen.getByText(/Déplacer : 12 ms/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Annuler" })).toBeNull();
  });

  it("filters by workflow and result, over the last 30 days by default", async () => {
    const { queries } = backend([[entry(1)]]);
    render(<HistoryScreen />);
    await screen.findByText("facture-1.pdf");

    await userEvent.selectOptions(screen.getByLabelText("Workflow"), "Factures");
    await userEvent.selectOptions(screen.getByLabelText("Résultat"), "Annulé");

    await waitFor(() =>
      expect(queries.at(-1)).toMatchObject({ workflow_id: invoices, status: "undone", offset: 0 }),
    );
    const first = queries[0] as { started_from: string | null };
    expect(first.started_from).not.toBeNull();
  });

  it("loads the next page on demand", async () => {
    const page = Array.from({ length: 50 }, (_, n) => entry(n + 10));
    const { queries } = backend([page, [entry(99)]]);
    render(<HistoryScreen />);

    await userEvent.click(await screen.findByRole("button", { name: "Afficher plus" }));

    expect(await screen.findByText("facture-99.pdf")).toBeTruthy();
    expect(queries.at(-1)).toMatchObject({ offset: 50 });
    expect(screen.queryByRole("button", { name: "Afficher plus" })).toBeNull();
  });

  it("undoes an execution", async () => {
    const { undone } = backend([[entry(1)]]);
    render(<HistoryScreen />);

    await userEvent.click(await screen.findByRole("button", { name: "Annuler" }));

    await waitFor(() => expect(undone).toEqual([{ id: "run_01J8ZK3V9Q4X7M2N5P6R8T0W1A" }]));
    expect(useUiStore.getState().toasts[0]?.messageKey).toBe("history.undone");
  });

  it("explains why an undo was refused", async () => {
    backend([[entry(1)]], () => {
      throw {
        code: "undo_refused",
        message_key: "errors.undo_refused",
        details: { kind: "undo", reason: "original_location_taken" },
      };
    });
    render(<HistoryScreen />);

    await userEvent.click(await screen.findByRole("button", { name: "Annuler" }));

    await waitFor(() =>
      expect(useUiStore.getState().toasts[0]?.messageKey).toBe(
        "history.undoRefused.original_location_taken",
      ),
    );
  });
});
