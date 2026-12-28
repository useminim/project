import { useTranslation } from "react-i18next";
import { AccountPanel } from "./AccountPanel";
import { RetentionPanel } from "./RetentionPanel";

/** Section « Paramètres » : le compte et la conservation de l'historique. */
export function SettingsScreen() {
  const { t } = useTranslation();

  return (
    <section className="section" aria-labelledby="section-title">
      <h1 id="section-title" className="section__title">
        {t("settings.title")}
      </h1>
      <AccountPanel />
      <RetentionPanel />
    </section>
  );
}
