// Avancement des dépôts de fichiers, alimenté par les événements de la file
// de traitement (`api/ingestion.ts`). Les données des documents restent côté
// Rust : seuls les compteurs et le résumé du dernier lot sont gardés ici.

import { create } from "zustand";
import type { IngestionProgress } from "../bindings/IngestionProgress";
import type { IngestionSummary } from "../bindings/IngestionSummary";

export interface BatchProgress {
  batch: number;
  done: number;
  total: number;
}

interface IngestionState {
  /** Lot en cours, s'il y en a un. */
  current: BatchProgress | null;
  /** Résumé du dernier lot terminé, jusqu'à ce que l'utilisateur le ferme. */
  summary: IngestionSummary | null;
  started: (batch: number) => void;
  progressed: (progress: IngestionProgress) => void;
  finished: (summary: IngestionSummary) => void;
  dismissSummary: () => void;
}

export const useIngestionStore = create<IngestionState>()((set) => ({
  current: null,
  summary: null,
  // Les événements d'un petit lot peuvent arriver avant la réponse de la
  // commande qui l'a lancé : un lot déjà avancé ou terminé n'est pas remis à
  // zéro, sinon l'interface resterait sur « Préparation des documents… ».
  started: (batch) =>
    set((state) =>
      state.current?.batch === batch || state.summary?.batch === batch
        ? state
        : { current: { batch, done: 0, total: 0 }, summary: null },
    ),
  progressed: ({ batch, done, total }) => set({ current: { batch, done, total } }),
  finished: (summary) =>
    set((state) => ({
      current: state.current?.batch === summary.batch ? null : state.current,
      summary,
    })),
  dismissSummary: () => set({ summary: null }),
}));
