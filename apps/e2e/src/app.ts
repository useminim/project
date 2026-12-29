// Lancement de l'application réelle pour les tests de bout en bout.
//
// Sous Linux, `tauri-driver` relaie WebDriver vers WebKitWebDriver ; sous
// Windows, msedgedriver s'attache à la webview de l'application lancée par le
// test. macOS n'a pas de pilote pour WKWebView et reste en recette manuelle
// (voir README.md). L'application est
// le build `e2e` (`pnpm build:e2e`) : toutes ses données vont dans un dossier
// temporaire, jamais dans le trousseau ni les dossiers de l'utilisateur.

import { type ChildProcess, spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readdir, readFile, realpath, rm } from "node:fs/promises";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { remote } from "webdriverio";

type Browser = WebdriverIO.Browser;

const repositoryRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const driverPort = 4444;
/** Port de débogage de la webview sous Windows (msedgedriver s'y attache). */
const debuggingPort = 9223;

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
  throw new Error(`Rien ne répond sur le port ${port}.`);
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

/**
 * Processus lancé par les tests, arrêté avec toute sa descendance. Le test
 * attend sa fin (5 s au plus) puis le détache : un processus récalcitrant ne
 * doit pas empêcher le lanceur de tests de se terminer.
 */
async function stop(child: ChildProcess): Promise<void> {
  const exited =
    child.exitCode !== null || child.signalCode !== null
      ? Promise.resolve()
      : new Promise<void>((done) => child.once("exit", () => done()));
  if (process.platform === "win32" && child.pid !== undefined) {
    // Sous Windows, `kill` n'arrête pas les enfants (processus PDFium,
    // processus de la webview).
    const killer = spawn("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore" });
    await new Promise<void>((done) => {
      killer.once("exit", () => done());
      killer.once("error", () => done());
    });
  } else {
    child.kill();
  }
  await Promise.race([exited, new Promise((wait) => setTimeout(wait, 5_000))]);
  child.unref();
}

/** Arrête tous les processus lancés par les tests. */
async function stopAll(processes: ChildProcess[]): Promise<void> {
  await Promise.all(processes.map(stop));
}

/**
 * TEMPORAIRE (diagnostic de la CI Windows) : processus de la webview et
 * leur ligne de commande, pour savoir si elle a démarré et avec quels
 * arguments.
 */
async function printWebviewProcesses(): Promise<void> {
  if (process.platform !== "win32" || !process.env.CI) {
    return;
  }
  const listing = spawn(
    "powershell",
    [
      "-NoProfile",
      "-Command",
      "Get-CimInstance Win32_Process | Where-Object { $_.Name -match 'msedgewebview2|minim-desktop' } | Format-List ProcessId,ParentProcessId,Name,CommandLine",
    ],
    { stdio: ["ignore", "inherit", "inherit"] },
  );
  await new Promise<void>((done) => {
    listing.once("exit", () => done());
    listing.once("error", () => done());
  });
}

/** Variables d'environnement de l'application : tout reste dans `root`. */
function appEnvironment(root: string): NodeJS.ProcessEnv {
  return {
    ...process.env,
    // Lu par le build `e2e` : données, logs et clé de la base.
    MINIM_E2E_DIR: join(root, "app"),
    // Données de la webview (cache, stockage local) : Linux, puis Windows.
    XDG_DATA_HOME: join(root, "xdg", "data"),
    XDG_CACHE_HOME: join(root, "xdg", "cache"),
    XDG_CONFIG_HOME: join(root, "xdg", "config"),
    WEBVIEW2_USER_DATA_FOLDER: join(root, "webview"),
    // Aucun projet Supabase : les tests ne sortent pas de la machine.
    MINIM_SUPABASE_URL: "",
    MINIM_SUPABASE_ANON_KEY: "",
  };
}

/**
 * Linux : tauri-driver lance l'application et relaie WebDriver vers
 * WebKitWebDriver.
 */
async function startWithTauriDriver(root: string, processes: ChildProcess[]): Promise<void> {
  const driver = spawn(process.env.TAURI_DRIVER ?? "tauri-driver", ["--port", String(driverPort)], {
    env: appEnvironment(root),
    stdio: ["ignore", "inherit", "inherit"],
  });
  processes.push(driver);
  await waitForPort(driverPort, 30_000);
}

/**
 * Windows : le test lance lui-même l'application, sa webview ouvrant un port
 * de débogage fixe, puis msedgedriver s'y attache (`debuggerAddress`). Lancée
 * par msedgedriver (via tauri-driver), la webview ne lui signalait pas son
 * port sur les runners de la CI.
 */
async function startWithEdgeDriver(root: string, processes: ChildProcess[]): Promise<void> {
  const edgeDriver =
    process.env.MINIM_E2E_NATIVE_DRIVER ??
    join(repositoryRoot, "target", "e2e", "msedgedriver.exe");
  if (!existsSync(edgeDriver)) {
    throw new Error(
      `msedgedriver introuvable (${edgeDriver}) : lancer \`pnpm --filter @minim/e2e fetch:edgedriver\`.`,
    );
  }
  const app = spawn(application(), [], {
    env: {
      ...appEnvironment(root),
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${debuggingPort}`,
    },
    stdio: ["ignore", "inherit", "inherit"],
  });
  processes.push(app);
  const driverArgs = [`--port=${driverPort}`];
  // TEMPORAIRE (diagnostic de la CI Windows) : journal détaillé, affiché si
  // l'application ne peut pas être pilotée.
  if (process.env.CI) {
    driverArgs.push("--verbose", `--log-path=${join(root, "msedgedriver.log")}`);
  }
  const driver = spawn(edgeDriver, driverArgs, { stdio: ["ignore", "inherit", "inherit"] });
  processes.push(driver);
  await Promise.all([waitForPort(debuggingPort, 60_000), waitForPort(driverPort, 30_000)]);
}

/** Lance l'application dans un dossier temporaire neuf. */
export async function launch(): Promise<RunningApp> {
  // `realpath` : sous macOS et Windows, le dossier temporaire peut passer par
  // un lien ou un nom court ; les chemins comparés doivent être les vrais.
  const root = await realpath(await mkdtemp(join(tmpdir(), "minim-e2e-")));
  const files = join(root, "files");
  await mkdir(files);

  const windows = process.platform === "win32";
  // Rempli dès le lancement de chaque processus, pour qu'un échec au
  // démarrage les arrête aussi.
  const processes: ChildProcess[] = [];
  try {
    await (windows ? startWithEdgeDriver(root, processes) : startWithTauriDriver(root, processes));
    const browser = await remote({
      hostname: "127.0.0.1",
      port: driverPort,
      logLevel: "warn",
      capabilities: {
        // Les pilotes de WebKitGTK et de WebView2 ne parlent pas WebDriver BiDi.
        "wdio:enforceWebDriverClassic": true,
        ...(windows
          ? {
              browserName: "webview2",
              "ms:edgeOptions": { debuggerAddress: `127.0.0.1:${debuggingPort}` },
            }
          : { "tauri:options": { application: application() } }),
      } as WebdriverIO.Capabilities,
    });
    await browser.setTimeout({ implicit: 0 });
    await (await browser.$("nav")).waitForDisplayed({ timeout: 30_000 });
    return {
      browser,
      files,
      close: async () => {
        await browser.deleteSession().catch(() => undefined);
        await stopAll(processes);
        await rm(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
      },
    };
  } catch (error) {
    await printWebviewProcesses();
    await stopAll(processes);
    await printAppLogs(join(root, "app", "logs"));
    // TEMPORAIRE (diagnostic de la CI Windows).
    const log = await readFile(join(root, "msedgedriver.log"), "utf8").catch(() => "");
    if (log) {
      console.error(`--- msedgedriver.log\n${log.split("\n").slice(-300).join("\n")}`);
    }
    await rm(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 }).catch(
      () => undefined,
    );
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
