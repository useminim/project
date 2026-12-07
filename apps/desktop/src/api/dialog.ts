import { open } from "@tauri-apps/plugin-dialog";

/**
 * Ouvre la boîte de dialogue système de choix d'un dossier. Renvoie le chemin
 * choisi, ou `null` si l'utilisateur annule. Le bouton « Nouveau dossier » est
 * proposé (macOS ne l'affiche pas par défaut), pour choisir un dossier qui
 * n'existe pas encore.
 */
export async function pickFolder(title: string, defaultPath?: string): Promise<string | null> {
  const chosen = await open({
    directory: true,
    multiple: false,
    title,
    defaultPath,
    canCreateDirectories: true,
  });
  return typeof chosen === "string" ? chosen : null;
}

/**
 * Ouvre la boîte de dialogue système de choix d'un fichier (ouverture
 * seulement). Renvoie le chemin choisi, ou `null` si l'utilisateur annule.
 */
export async function pickFile(title: string): Promise<string | null> {
  const chosen = await open({ directory: false, multiple: false, title });
  return typeof chosen === "string" ? chosen : null;
}
