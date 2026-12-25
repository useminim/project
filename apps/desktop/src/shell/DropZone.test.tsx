import { act, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { FileDropHandlers } from "../api";
import * as api from "../api";
import type { IngestionProgress } from "../bindings/IngestionProgress";
import type { IngestionSummary } from "../bindings/IngestionSummary";
import { useIngestionStore } from "../state/ingestion";
import { useUiStore } from "../state/ui";
import { DropZone } from "./DropZone";

vi.mock("../api", async (original) => ({
  ...(await original<typeof import("../api")>()),
  onFileDrop: vi.fn(),
  ingestPaths: vi.fn(),
  onIngestionProgress: vi.fn(),
  onIngestionFinished: vi.fn(),
}));

let drop: FileDropHandlers;
let onProgress: (progress: IngestionProgress) => void;
let onFinished: (summary: IngestionSummary) => void;

beforeEach(() => {
  vi.mocked(api.onFileDrop).mockImplementation(async (handlers) => {
    drop = handlers;
    return () => {};
  });
  vi.mocked(api.onIngestionProgress).mockImplementation(async (callback) => {
    onProgress = callback;
    return () => {};
  });
  vi.mocked(api.onIngestionFinished).mockImplementation(async (callback) => {
    onFinished = callback;
    return () => {};
  });
});

const summary: IngestionSummary = {
  batch: 4,
  total: 1,
  processed: 1,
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

describe("DropZone", () => {
  it("shows the overlay only while files hover the window", async () => {
    render(<DropZone />);
    await waitFor(() => expect(api.onFileDrop).toHaveBeenCalled());

    act(() => drop.onHover(true));
    expect(screen.getByText("Déposez vos documents ici")).toBeTruthy();

    act(() => drop.onHover(false));
    expect(screen.queryByText("Déposez vos documents ici")).toBeNull();
  });

  it("sends dropped paths to the queue and follows the batch", async () => {
    vi.mocked(api.ingestPaths).mockResolvedValue(4);
    render(<DropZone />);
    await waitFor(() => expect(api.onFileDrop).toHaveBeenCalled());

    act(() => drop.onDrop(["/Factures", "/scan.pdf"]));
    await waitFor(() => expect(useIngestionStore.getState().current?.batch).toBe(4));
    act(() =>
      onProgress({ batch: 4, done: 1, total: 1, name: "scan.pdf", outcome: { kind: "processed" } }),
    );
    expect(useIngestionStore.getState().current).toEqual({ batch: 4, done: 1, total: 1 });
    act(() => onFinished(summary));

    expect(api.ingestPaths).toHaveBeenCalledWith(["/Factures", "/scan.pdf"]);
    expect(useIngestionStore.getState().current).toBeNull();
    expect(useIngestionStore.getState().summary).toEqual(summary);
  });

  it("tells the user when the drop cannot start", async () => {
    vi.mocked(api.ingestPaths).mockRejectedValue(new Error("stockage indisponible"));
    render(<DropZone />);
    await waitFor(() => expect(api.onFileDrop).toHaveBeenCalled());

    act(() => drop.onDrop(["/scan.pdf"]));

    await waitFor(() =>
      expect(useUiStore.getState().toasts.map((toast) => toast.messageKey)).toEqual([
        "ingestion.dropFailed",
      ]),
    );
  });
});
