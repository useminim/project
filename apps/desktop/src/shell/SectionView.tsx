import { HistoryScreen } from "../history/HistoryScreen";
import { SettingsScreen } from "../settings/SettingsScreen";
import type { Section } from "../state/ui";
import { WaitingZoneScreen } from "../waitingZone/WaitingZoneScreen";
import { WorkflowsScreen } from "../workflows/WorkflowsScreen";

/** Contenu d'une section. */
export function SectionView({ section }: { section: Section }) {
  switch (section) {
    case "workflows":
      return <WorkflowsScreen />;
    case "waitingZone":
      return <WaitingZoneScreen />;
    case "history":
      return <HistoryScreen />;
    case "settings":
      return <SettingsScreen />;
  }
}
