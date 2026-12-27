import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { IngestionProgress } from "../bindings/IngestionProgress";
import type { IngestionSummary } from "../bindings/IngestionSummary";
import {
  cancelIngestion,
  INGESTION_FINISHED,
  INGESTION_PROGRESS,
  ingestPaths,
  onIngestionFinished,
  onIngestionProgress,
} from "./ingestion";

afterEach(() => {
  clearMocks();
});

const summary: IngestionSummary = {
  batch: 3,
  total: 2,
  processed: 1,
  waiting: 0,
  already_in_progress: 0,
  unsupported: 1,
  unsupported_extensions: ["zip"],
  too_large: 0,
  missing: 0,
  cancelled: 0,
  failed: 0,
  over_limit: 0,
};

describe("ingestion commands", () => {
  it("sends a batch, then cancels it", async () => {
    const calls: Array<{ command: string; args: unknown }> = [];
    mockIPC((command, args) => {
      calls.push({ command, args });
      return command === "ingest_paths" ? 3 : null;
    });

    const batch = await ingestPaths(["/Factures/a.pdf"]);
    await cancelIngestion(batch);

    expect(batch).toBe(3);
    expect(calls).toEqual([
      { command: "ingest_paths", args: { paths: ["/Factures/a.pdf"] } },
      { command: "cancel_ingestion", args: { batch: 3 } },
    ]);
  });

  it("passes progress and summaries to their listeners", async () => {
    mockIPC(() => null, { shouldMockEvents: true });
    const onProgress = vi.fn();
    const onFinished = vi.fn();
    const progress: IngestionProgress = {
      batch: 3,
      done: 1,
      total: 2,
      name: "a.pdf",
      outcome: { kind: "processed" },
    };

    const stopProgress = await onIngestionProgress(onProgress);
    const stopFinished = await onIngestionFinished(onFinished);
    await emit(INGESTION_PROGRESS, progress);
    await emit(INGESTION_FINISHED, summary);
    stopProgress();
    stopFinished();

    expect(onProgress).toHaveBeenCalledWith(progress);
    expect(onFinished).toHaveBeenCalledWith(summary);
  });
});
