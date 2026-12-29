import { describe, expect, it } from "vitest";
import type { IngestionSummary } from "../bindings/IngestionSummary";
import { useIngestionStore } from "./ingestion";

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

describe("ingestion store", () => {
  it("tracks a batch from start to summary", () => {
    const { started, progressed, finished } = useIngestionStore.getState();

    started(4);
    progressed({
      batch: 4,
      done: 1,
      total: 1,
      name: "facture.pdf",
      outcome: { kind: "processed" },
    });
    finished(summary);

    expect(useIngestionStore.getState().current).toBeNull();
    expect(useIngestionStore.getState().summary).toEqual(summary);
  });

  it("keeps the summary of a batch that finished before its start was known", () => {
    const { started, progressed, finished } = useIngestionStore.getState();

    progressed({
      batch: 4,
      done: 1,
      total: 1,
      name: "facture.pdf",
      outcome: { kind: "processed" },
    });
    finished(summary);
    started(4);

    expect(useIngestionStore.getState().current).toBeNull();
    expect(useIngestionStore.getState().summary).toEqual(summary);
  });

  it("keeps the progress of a batch already under way", () => {
    const { started, progressed } = useIngestionStore.getState();

    progressed({
      batch: 4,
      done: 2,
      total: 5,
      name: "facture.pdf",
      outcome: { kind: "processed" },
    });
    started(4);

    expect(useIngestionStore.getState().current).toEqual({ batch: 4, done: 2, total: 5 });
  });
});
