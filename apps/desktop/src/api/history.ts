// Historique des exécutions : une fonction typée par commande Tauri
// (`src-tauri/src/commands/history.rs`), et l'abonnement à l'événement émis
// après une annulation.

import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { ExecutionLogQuery } from "../bindings/ExecutionLogQuery";
import type { HistoryEntry } from "../bindings/HistoryEntry";
import type { RunId } from "../bindings/RunId";
import { invokeCommand } from "./invoke";

/** Nom de l'événement émis après une annulation. */
export const HISTORY_CHANGED = "history_changed";

/** Exécutions qui répondent aux critères, de la plus récente à la plus ancienne. */
export function listExecutions(query: Partial<ExecutionLogQuery>): Promise<HistoryEntry[]> {
  return invokeCommand<HistoryEntry[]>("list_executions", { query });
}

/**
 * Annule une exécution : les fichiers reviennent à leur état d'avant. Erreur
 * `undo_refused` (raison dans `details`) si les fichiers ont changé depuis.
 */
export function undoExecution(id: RunId): Promise<void> {
  return invokeCommand<void>("undo_execution", { id });
}

/** Durée de conservation du journal, en jours. */
export function getHistoryRetention(): Promise<number> {
  return invokeCommand<number>("get_history_retention");
}

/** Change la durée de conservation du journal (1 à 3 650 jours). */
export function setHistoryRetention(days: number): Promise<void> {
  return invokeCommand<void>("set_history_retention", { days });
}

/** Appelle `onChange` après chaque annulation ; renvoie la fonction de désabonnement. */
export function onHistoryChanged(onChange: () => void): Promise<UnlistenFn> {
  return listen(HISTORY_CHANGED, () => onChange());
}
