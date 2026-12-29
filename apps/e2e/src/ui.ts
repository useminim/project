// Recherche des éléments par ce que l'utilisateur voit : texte des boutons,
// libellé des champs. Les espaces insécables de la typographie française sont
// lus comme des espaces ordinaires.

import { Key } from "webdriverio";

type Browser = WebdriverIO.Browser;

const timeout = 30_000;

/** Expression XPath d'une chaîne quelconque (apostrophes comprises). */
function literal(text: string): string {
  if (!text.includes('"')) {
    return `"${text}"`;
  }
  return `concat(${text
    .split('"')
    .map((part) => `"${part}"`)
    .join(", '\"', ")})`;
}

/** Texte de l'élément, espaces insécables remplacés. */
const visibleText = `normalize-space(translate(., "\u00a0\u202f", "  "))`;

/** Bouton dont le texte est exactement `name`, dans `scope` si indiqué. */
export async function button(browser: Browser, name: string, scope = "") {
  const element = browser.$(`${scope}//button[${visibleText} = ${literal(name)}]`);
  await element.waitForClickable({ timeout });
  return element;
}

/** Clique sur le bouton `name`. */
export async function click(browser: Browser, name: string, scope = ""): Promise<void> {
  await (await button(browser, name, scope)).click();
}

/** Champ associé au libellé `label`. */
export async function field(browser: Browser, label: string) {
  const labelElement = browser.$(`//label[${visibleText} = ${literal(label)}]`);
  await labelElement.waitForExist({ timeout }).catch(() => undefined);
  const id = await labelElement.getAttribute("for").catch(() => null);
  if (!id) {
    throw new Error(`Aucun champ « ${label} ».`);
  }
  const element = browser.$(`[id="${id}"]`);
  await element.waitForEnabled({ timeout });
  return element;
}

/**
 * Remplace le contenu du champ `label` par `value`. Un champ contrôlé par
 * React peut retrouver sa valeur juste après avoir été vidé : la saisie est
 * vérifiée et reprise si besoin.
 */
export async function fill(browser: Browser, label: string, value: string): Promise<void> {
  const element = await field(browser, label);
  for (let attempt = 0; attempt < 3; attempt += 1) {
    await element.click();
    await browser.keys([Key.Ctrl, "a"]);
    await browser.keys(Key.Backspace);
    await element.addValue(value);
    if ((await element.getValue()) === value) {
      return;
    }
  }
  throw new Error(`Le champ « ${label} » n'a pas pu être rempli.`);
}

/** Attend que `text` apparaisse dans la page. */
export async function waitForText(browser: Browser, text: string): Promise<void> {
  let body = "";
  try {
    await browser.waitUntil(
      async () => {
        // biome-ignore lint/performance/useDomNodeTextContent: seul le texte affiché compte.
        const visible = await browser.execute(() => document.body.innerText);
        body = visible.replace(/[\u00a0\u202f]/g, " ");
        return body.includes(text);
      },
      { timeout },
    );
  } catch {
    // Le texte de la page aide à comprendre un échec en CI.
    throw new Error(`Texte absent de la page : « ${text} ». Page :\n${body}`);
  }
}

/** Ouvre la section `name` de la barre latérale. */
export async function openSection(browser: Browser, name: string): Promise<void> {
  await click(browser, name, "//nav");
}
