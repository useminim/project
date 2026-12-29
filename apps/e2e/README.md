# Tests de bout en bout

Parcours principaux joués sur l'application réelle, sous Windows et Linux, en CI (job `End-to-end`) : créer un workflow, déposer un PDF, vérifier les fichiers sur le disque, annuler depuis l'historique, décider en zone d'attente.

- **Outils** : sous Linux, [`tauri-driver`](https://v2.tauri.app/develop/tests/webdriver/) (MIT/Apache-2.0) lance l'application et relaie WebDriver vers WebKitWebDriver. Sous Windows, le test lance l'application avec un port de débogage pour sa webview, et msedgedriver s'y attache (`debuggerAddress`). WebView2 ignore la variable `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` dès que l'application fixe ses propres arguments, ce que fait toujours Tauri : le build `e2e` la transmet donc lui-même à sa webview (les installeurs ne le font pas). Les tests utilisent WebdriverIO (MIT) et l'exécuteur de tests de Node (`node --test`).
- **Application testée** : le build `e2e` (`pnpm build:e2e`). Il lit `MINIM_E2E_DIR` et y garde ses données, ses logs et la clé de sa base. Le trousseau, les dossiers de l'utilisateur et le réseau ne sont jamais utilisés. Chaque lancement part d'un dossier temporaire neuf, supprimé à la fin.
- **Documents** : des PDF synthétiques écrits par les tests (`src/pdf.ts`). Aucun document réel.

## Lancer les tests

Une fois :

- **Linux** : `cargo install tauri-driver --version 2.2.0 --locked`, puis `sudo apt-get install webkitgtk-webdriver` (`webkit2gtk-driver` avant Ubuntu 26.04), et `xvfb` sans écran (CI).
- **Windows** : `pnpm --filter @minim/e2e fetch:edgedriver` (à relancer après une mise à jour de WebView2).

Puis :

```sh
pnpm build:e2e
pnpm e2e            # Linux sans écran : xvfb-run --auto-servernum pnpm e2e
```

`pnpm build:e2e` écrit dans `target/debug/` : relancez-le après un `pnpm dev` ou un `cargo build`, qui remplacent l'exécutable.

## Ce que WebDriver ne sait pas faire

- **Glisser-déposer depuis l'explorateur** : le test émet l'événement que Tauri envoie au dépôt (`tauri://drag-drop`), avec les vrais chemins. Seul le build `e2e` permet à la page de l'émettre ; la suite est celle de l'application. Le geste lui-même est couvert par la recette manuelle.
- **Sélecteur de dossier** : c'est une fenêtre du système. Le test intercepte, dans la page seulement, la requête IPC vers le plugin de dialogue et y répond un dossier du test.

## macOS : recette manuelle

`tauri-driver` ne prend pas en charge macOS (pas de pilote WebDriver pour WKWebView). Avant chaque version, vérifier à la main sur un Mac, avec des documents de test :

1. Créer un workflow « le nom contient facture » → renommer `classé_{original_name}` → déplacer vers un dossier choisi, avec un nouveau sous-dossier.
2. Glisser un PDF `facture-….pdf` depuis le Finder : résumé « 1 document rangé », fichier renommé dans le nouveau sous-dossier, plus rien à l'emplacement d'origine.
3. Historique → Annuler : le fichier revient à sa place d'origine, sous son nom d'origine.
4. Glisser un dossier contenant un PDF qu'aucun workflow ne reconnaît : résumé « 1 document attend votre décision ».
5. Zone d'attente : le document est listé avec son aperçu ; « Retirer de la liste » le retire sans toucher au fichier.
6. Fermer puis rouvrir l'application : workflows et historique sont toujours là.
