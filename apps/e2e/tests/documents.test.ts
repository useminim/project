// Parcours principaux sur l'application réelle : créer un workflow, déposer
// des documents, vérifier les fichiers sur le disque, annuler depuis
// l'historique, décider en zone d'attente. Tous les documents sont des PDF
// synthétiques créés pour le test.

import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { after, before, describe, test } from "node:test";
import { answerFolderPicker, dropFiles, launch, type RunningApp } from "../src/app.ts";
import { syntheticPdf } from "../src/pdf.ts";
import { click, fill, openSection, waitForText } from "../src/ui.ts";

/** Attend que `check` réussisse : le disque peut suivre l'interface de peu. */
async function eventually(check: () => boolean, message: string): Promise<void> {
  const deadline = Date.now() + 10_000;
  while (!check()) {
    if (Date.now() > deadline) {
      assert.fail(message);
    }
    await new Promise((wait) => setTimeout(wait, 100));
  }
}

describe("documents", () => {
  let app: RunningApp;

  before(async () => {
    app = await launch();
  });

  after(async () => {
    await app?.close();
  });

  test("files a dropped PDF with a new workflow, then undoes it", async () => {
    const { browser, files } = app;
    const accounting = join(files, "Comptabilité");
    await mkdir(accounting);
    await answerFolderPicker(browser, accounting);

    await click(browser, "Créer un workflow");
    await fill(browser, "Texte à trouver dans le nom", "facture");
    await click(browser, "Suivant");
    await click(browser, "+ Renommer");
    await fill(browser, "Nouveau nom", "classé_{original_name}");
    await click(browser, "+ Déplacer");
    await click(browser, "Choisir un dossier…");
    await fill(browser, "Nouveau sous-dossier (facultatif)", "Factures 2026");
    await click(browser, "Suivant");
    await click(browser, "Créer le workflow");
    await waitForText(browser, "Workflow créé.");

    const inbox = join(files, "Reçus");
    await mkdir(inbox);
    const original = join(inbox, "facture-mars.pdf");
    const content = syntheticPdf("Facture de test 2026-03-15");
    await writeFile(original, content);

    await dropFiles(browser, [original]);
    await waitForText(browser, "1 document rangé");

    const filed = join(accounting, "Factures 2026", "classé_facture-mars.pdf");
    await eventually(() => existsSync(filed), "le document rangé est introuvable");
    assert.equal(existsSync(original), false, "le document est resté à son emplacement");
    assert.deepEqual(await readFile(filed), content);
    await click(browser, "Fermer");

    await openSection(browser, "Historique");
    await click(browser, "Annuler", "//main");
    await waitForText(
      browser,
      "Exécution annulée : les fichiers sont revenus à leur état d'avant.",
    );

    await eventually(() => existsSync(original), "le document n'est pas revenu à sa place");
    assert.equal(existsSync(filed), false, "le document rangé est toujours là");
    assert.deepEqual(await readFile(original), content);
  });

  test("sends an unknown document from a dropped folder to the waiting zone", async () => {
    const { browser, files } = app;
    const folder = join(files, "Scans");
    await mkdir(folder);
    const statement = join(folder, "releve-avril.pdf");
    const content = syntheticPdf("Releve de test");
    await writeFile(statement, content);

    await openSection(browser, "Workflows");
    await dropFiles(browser, [folder]);
    await waitForText(browser, "1 document attend votre décision");

    await click(browser, "Voir la zone d'attente");
    await waitForText(browser, "releve-avril.pdf");
    await waitForText(browser, "Aucun workflow ne reconnaît ce document.");
    await click(browser, "Retirer de la liste");
    await waitForText(browser, "Document retiré de la liste. Le fichier n'a pas été touché.");

    assert.deepEqual(await readFile(statement), content);
    await waitForText(browser, "Aucun document en attente");
  });
});
