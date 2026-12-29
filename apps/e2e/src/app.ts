// Lancement de l'application réelle pour les tests de bout en bout.
//
// `tauri-driver` relaie WebDriver vers le pilote du système (WebKitWebDriver
// sous Linux, msedgedriver sous Windows) ; macOS n'a pas de pilote pour
// WKWebView et reste en recette manuelle (voir README.md). L'application est
// le build `e2e` (`pnpm build:e2e`) : toutes ses données vont dans un dossier
// temporaire, jamais dans le trousseau ni les dossiers de l'utilisateur.

import { type ChildProcess, spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readdir, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { remote } from "webdriverio";

type Browser = WebdriverIO.Browser;

const repositoryRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const driverPort = 4444;

/** Exécutable du build `e2e`, ou celui indiqué par `MINIM_E2E_APP`. */
function application(): string {
  const configured = process.env.MINIM_E2E_APP;
  if (configured) {
    return resolve(configured);
  }
  const executable = process.platform === "win32" ? "minim-desktop.exe" : "minim-desktop";
  const path = join(repositoryRoot, "target", "debug", executable);
  if (!existsSync(path)) {
    throw new Error(`Application introuvable (${path}) : lancer d'abord \`pnpm build:e2e\`.`);
  }
  return path;
}

/** Attend qu'un serveur écoute sur `port`, ou échoue après `timeoutMs`. */
async function waitForPort(port: number, timeoutMs: number): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const open = await new Promise<boolean>((done) => {
      const socket = connect(port, "127.0.0.1");
      socket.once("connect", () => {
        socket.end();
        done(true);
      });
      socket.once("error", () => done(false));
    });
    if (open) {
      return;
    }
    await new Promise((wait) => setTimeout(wait, 200));
  }
  throw new Error(`tauri-driver ne répond pas sur le port ${port}.`);
}

/**
 * Affiche les logs de l'application quand elle n'a pas pu être pilotée : sans
 * eux, un échec en CI est muet. Ils ne contiennent ni contenu de document ni
 * donnée personnelle.
 */
async function printAppLogs(directory: string): Promise<void> {
  const files = await readdir(directory).catch(() => []);
  if (files.length === 0) {
    console.error(`Aucun log de l'application dans ${directory}.`);
  }
  for (const file of files) {
    const content = await readFile(join(directory, file), "utf8").catch(() => "");
    console.error(`--- ${file}\n${content}`);
  }
}

/** Application lancée, avec son dossier de fichiers de test. */
export interface RunningApp {
  browser: Browser;
  /** Dossier où les tests créent les fichiers « de l'utilisateur ». */
  files: string;
  close: () => Promise<void>;
}

/** Lance l'application dans un dossier temporaire neuf. */
export async function launch(): Promise<RunningApp> {
  // `realpath` : sous macOS et Windows, le dossier temporaire peut passer par
  // un lien ou un nom court ; les chemins comparés doivent être les vrais.
  const root = await realpath(await mkdtemp(join(tmpdir(), "minim-e2e-")));
  const files = join(root, "files");
  await mkdir(files);

  const args = ["--port", String(driverPort)];
  // Sous Windows, le msedgedriver de `pnpm --filter @minim/e2e fetch:edgedriver`.
  const fetchedEdgeDriver = join(repositoryRoot, "target", "e2e", "msedgedriver.exe");
  const nativeDriver =
    process.env.MINIM_E2E_NATIVE_DRIVER ??
    (process.platform === "win32" && existsSync(fetchedEdgeDriver) ? fetchedEdgeDriver : undefined);
  // TEMPORAIRE (diagnostic de la CI Windows) : en CI, msedgedriver écrit un
  // journal détaillé, affiché si l'application ne peut pas être pilotée.
  const driverLog = join(root, "msedgedriver.log");
  if (nativeDriver && process.platform === "win32" && process.env.CI) {
    const wrapper = join(root, "msedgedriver-verbose.cmd");
    await writeFile(wrapper, `@"${nativeDriver}" %* --verbose --log-path="${driverLog}"\r\n`);
    args.push("--native-driver", wrapper);
  } else if (nativeDriver) {
    args.push("--native-driver", nativeDriver);
  }
  const driver: ChildProcess = spawn(process.env.TAURI_DRIVER ?? "tauri-driver", args, {
    env: {
      ...process.env,
      // Lu par le build `e2e` : données, logs et clé de la base.
      MINIM_E2E_DIR: join(root, "app"),
      // Données de la webview sous Linux (cache, stockage local). Sous
      // Windows, msedgedriver lance la webview avec son propre dossier
      // temporaire : le forcer ici l'empêcherait de s'y connecter.
      XDG_DATA_HOME: join(root, "xdg", "data"),
      XDG_CACHE_HOME: join(root, "xdg", "cache"),
      XDG_CONFIG_HOME: join(root, "xdg", "config"),
      // Aucun projet Supabase : les tests ne sortent pas de la machine.
      MINIM_SUPABASE_URL: "",
      MINIM_SUPABASE_ANON_KEY: "",
    },
    stdio: ["ignore", "inherit", "inherit"],
  });

  try {
    await waitForPort(driverPort, 30_000);
    const browser = await remote({
      hostname: "127.0.0.1",
      port: driverPort,
      logLevel: "warn",
      capabilities: {
        // Les pilotes de WebKitGTK et de WebView2 ne parlent pas WebDriver BiDi.
        "wdio:enforceWebDriverClassic": true,
        "tauri:options": { application: application() },
      } as WebdriverIO.Capabilities,
    });
    await browser.setTimeout({ implicit: 0 });
    await (await browser.$("nav")).waitForDisplayed({ timeout: 30_000 });
    return {
      browser,
      files,
      close: async () => {
        await browser.deleteSession().catch(() => undefined);
        driver.kill();
        await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
      },
    };
  } catch (error) {
    driver.kill();
    await printAppLogs(join(root, "app", "logs"));
    // TEMPORAIRE (diagnostic de la CI Windows).
    const log = await readFile(driverLog, "utf8").catch(() => "");
    if (log) {
      console.error(`--- msedgedriver.log\n${log.split("\n").slice(-300).join("\n")}`);
    }
    await rm(root, { recursive: true, force: true }).catch(() => undefined);
    throw error;
  }
}

/**
 * Le sélecteur de dossier est une fenêtre du système, hors d'atteinte de
 * WebDriver : il répond `folder` sans s'ouvrir. Seule la page est modifiée,
 * le temps du test : sa requête IPC vers le plugin de dialogue reçoit la
 * réponse qu'aurait donnée Tauri, les autres partent normalement.
 */
export async function answerFolderPicker(browser: Browser, folder: string): Promise<void> {
  await browser.execute((answer: string) => {
    const send = window.fetch.bind(window);
    window.fetch = (input: RequestInfo | URL, init?: RequestInit) =>
      String(input).endsWith("/plugin%3Adialog%7Copen")
        ? Promise.resolve(
            new Response(JSON.stringify(answer), {
              headers: { "Content-Type": "application/json", "Tauri-Response": "ok" },
            }),
          )
        : send(input, init);
  }, folder);
}

/**
 * Dépose des fichiers sur la fenêtre. WebDriver ne sait pas faire glisser un
 * fichier depuis l'explorateur : le test émet l'événement que Tauri envoie
 * au dépôt, avec les vrais chemins, et toute la suite est celle de
 * l'application (zone de dépôt, file de traitement, workflows).
 */
export async function dropFiles(browser: Browser, paths: string[]): Promise<void> {
  await browser.execute(async (dropped: string[]) => {
    const internals = (window as unknown as { __TAURI_INTERNALS__: TauriInternals })
      .__TAURI_INTERNALS__;
    await internals.invoke("plugin:event|emit", {
      event: "tauri://drag-drop",
      payload: { paths: dropped, position: { x: 10, y: 10 } },
    });
  }, paths);
}

interface TauriInternals {
  invoke: (command: string, args?: unknown, options?: unknown) => Promise<unknown>;
}
