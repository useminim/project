// Télécharge msedgedriver (Windows seulement), à la version exacte du runtime
// WebView2 installé : tauri-driver le lance pour piloter la fenêtre de minim.
// msedgedriver est un outil de test gratuit de Microsoft ; il n'est jamais
// distribué avec l'application. Destination : target/e2e/msedgedriver.exe.

import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { arch } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

if (process.platform !== "win32") {
  console.log("msedgedriver : seulement sous Windows.");
  process.exit(0);
}

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const destination = join(root, "target", "e2e");
const driver = join(destination, "msedgedriver.exe");
const versionFile = join(destination, "msedgedriver.version");

// Runtime WebView2 « Evergreen » : installation pour la machine, sinon pour
// l'utilisateur.
const client = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
const keys = [
  `HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\${client}`,
  `HKLM\\SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\${client}`,
  `HKCU\\Software\\Microsoft\\EdgeUpdate\\Clients\\${client}`,
];

function webView2Version() {
  for (const key of keys) {
    try {
      const output = execFileSync("reg", ["query", key, "/v", "pv"], { encoding: "utf8" });
      const version = output.match(/pv\s+REG_SZ\s+([\d.]+)/)?.[1];
      if (version && version !== "0.0.0.0") {
        return version;
      }
    } catch {
      // Clé absente : essayer la suivante.
    }
  }
  throw new Error("Runtime WebView2 introuvable.");
}

const version = webView2Version();
if (existsSync(driver) && existsSync(versionFile)) {
  if (readFileSync(versionFile, "utf8") === version) {
    console.log(`msedgedriver ${version} déjà présent.`);
    process.exit(0);
  }
}

const platform = arch() === "arm64" ? "arm64" : "win64";
const url = `https://msedgedriver.microsoft.com/${version}/edgedriver_${platform}.zip`;
console.log(`Téléchargement de msedgedriver ${version} (${platform})…`);
const response = await fetch(url);
if (!response.ok) {
  throw new Error(`Téléchargement impossible (${response.status}) : ${url}`);
}

mkdirSync(destination, { recursive: true });
const archive = join(destination, "edgedriver.zip");
writeFileSync(archive, Buffer.from(await response.arrayBuffer()));
// `tar` de Windows (bsdtar) sait lire les archives zip.
execFileSync("tar", ["-xf", archive, "-C", destination, "msedgedriver.exe"]);
rmSync(archive);
writeFileSync(versionFile, version);
console.log(`msedgedriver prêt : ${driver}`);
