import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import * as api from "../api";
import type { IngestionSummary } from "../bindings/IngestionSummary";
import { useIngestionStore } from "../state/ingestion";
import { useUiStore } from "../state/ui";
import { IngestionPanel } from "./IngestionPanel";

vi.mock("../api", async (original) => ({
  ...(await original<typeof import("../api")>()),
  cancelIngestion: vi.fn(async () => {}),
}));

const empty: IngestionSummary = {
  batch: 2,
  total: 0,
  processed: 0,
  waiting: 0,
  already_in_progress: 0,
  unsupported: 0,
  unsupported_extensions: [],
  too_large: 0,
  missing: 0,
  cancelled: 0,
  failed: 0,
  over_limit: 0,
};

describe("IngestionPanel", () => {
  it("shows nothing when no batch ran", () => {
    const { container } = render(<IngestionPanel />);

    expect(container.textContent).toBe("");
  });

  it("shows the progress of the current batch and cancels it", async () => {
    useIngestionStore.setState({ current: { batch: 2, done: 12, total: 50 } });
    render(<IngestionPanel />);

    expect(screen.getByText("Traitement des documents : 12 sur 50")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Annuler" }));

    expect(api.cancelIngestion).toHaveBeenCalledWith(2);
  });

  it("summarizes only what happened, in plain words", () => {
    useIngestionStore.setState({
      summary: {
        ...empty,
        total: 6,
        processed: 3,
        waiting: 1,
        unsupported: 2,
        unsupported_extensions: ["msg", "zip"],
      },
    });
    render(<IngestionPanel />);

    expect(screen.getAllByRole("listitem").map((item) => item.textContent)).toEqual([
      "3 documents rangés",
      "1 document attend votre décision",
      "2 fichiers ignorés : format pas encore pris en charge (.msg, .zip)",
    ]);
  });

  it("opens the waiting zone from the summary", async () => {
    useIngestionStore.setState({ summary: { ...empty, total: 1, waiting: 1 } });
    render(<IngestionPanel />);

    await userEvent.click(screen.getByRole("button", { name: "Voir la zone d'attente" }));

    expect(useUiStore.getState().section).toBe("waitingZone");
    expect(useIngestionStore.getState().summary).toBeNull();
  });

  it("closes the summary", async () => {
    useIngestionStore.setState({ summary: { ...empty, total: 1, processed: 1 } });
    render(<IngestionPanel />);

    await userEvent.click(screen.getByRole("button", { name: "Fermer" }));

    expect(screen.queryByText("Dépôt terminé")).toBeNull();
    expect(screen.queryByRole("button", { name: "Voir la zone d'attente" })).toBeNull();
  });
});
