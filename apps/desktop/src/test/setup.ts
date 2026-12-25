// Préparation des tests d'interface (environnement happy-dom).

import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";
import { i18n } from "../i18n";
import { useIngestionStore } from "../state/ingestion";
import { useTrialStore } from "../state/trial";
import { useUiStore } from "../state/ui";
import { useWizardStore } from "../state/wizard";

const initialUiState = useUiStore.getState();
const initialWizardState = useWizardStore.getState();
const initialTrialState = useTrialStore.getState();
const initialIngestionState = useIngestionStore.getState();

afterEach(async () => {
  cleanup();
  localStorage.clear();
  useUiStore.setState(initialUiState, true);
  useWizardStore.setState(initialWizardState, true);
  useTrialStore.setState(initialTrialState, true);
  useIngestionStore.setState(initialIngestionState, true);
  await i18n.changeLanguage("fr");
});
