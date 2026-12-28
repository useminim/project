import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { getHistoryRetention, setHistoryRetention } from "../api";
import { Button } from "../components/Button";
import { TextField } from "../components/TextField";
import { useUiStore } from "../state/ui";

/** Durée de conservation du journal des exécutions. */
export function RetentionPanel() {
  const { t } = useTranslation();
  const showToast = useUiStore((state) => state.showToast);
  const [days, setDays] = useState<string | null>(null);
  const [invalid, setInvalid] = useState(false);

  useEffect(() => {
    getHistoryRetention()
      .then((value) => setDays(String(value)))
      .catch(() => setDays(null));
  }, []);

  if (days === null) {
    return null;
  }
  const save = () => {
    const value = Number(days);
    if (!Number.isInteger(value) || value < 1 || value > 3650) {
      setInvalid(true);
      return;
    }
    setInvalid(false);
    setHistoryRetention(value)
      .then(() => showToast("success", "settings.history.saved"))
      .catch(() => showToast("error", "errors.internal"));
  };

  return (
    <section className="account" aria-labelledby="retention-title">
      <h2 id="retention-title" className="account__title">
        {t("settings.history.title")}
      </h2>
      <p className="section__help">{t("settings.history.intro")}</p>
      <TextField
        label={t("settings.history.days")}
        hint={t("settings.history.daysHint")}
        error={invalid ? t("settings.history.invalid") : undefined}
        type="number"
        min={1}
        max={3650}
        value={days}
        onChange={(event) => setDays(event.target.value)}
      />
      <Button variant="primary" onClick={save}>
        {t("settings.history.save")}
      </Button>
    </section>
  );
}
