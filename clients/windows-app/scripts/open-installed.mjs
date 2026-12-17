// Opens the installed Winfall's main window through WebView2's debug port
// (CI or a test PC only) and checks a person would see a working app:
// first run, onboarding with Demo, then Home after a reload. Prints every
// script error and the window's text, and saves screenshots.
//
//   set WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222
//   start Winfall.exe
//   node scripts/open-installed.mjs
import { createRequire } from "node:module";
import { mkdirSync } from "node:fs";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT ?? "playwright-core");
const port = process.env.CDP_PORT ?? "9222";
const out = process.env.SHOTS ?? "shots";
mkdirSync(out, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const problems = [];

let browser = null;
let why = null;
for (let i = 0; i < 60 && !browser; i++) {
  try {
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  } catch (e) {
    why = e;
    await sleep(1000);
  }
}
if (!browser) throw new Error(`the Winfall window never opened its debug port: ${why?.message ?? why}`);

let main = null;
for (let i = 0; i < 30 && !main; i++) {
  const pages = browser.contexts().flatMap((c) => c.pages());
  main = pages.find((p) => /\/index\.html$|\/$/.test(new URL(p.url()).pathname)) ?? null;
  if (!main) await sleep(1000);
}
if (!main) throw new Error("no main window");
main.on("console", (m) => console.log(`console.${m.type()}: ${m.text()}`));
main.on("pageerror", (e) => {
  console.log(`page error: ${e.stack ?? e}`);
  problems.push(String(e));
});

async function look(name) {
  await sleep(4000);
  const text = await main.evaluate(() => document.body.innerText);
  console.log(`--- ${name} ---\n${text}\n---`);
  const direct = await main.evaluate(async () => {
    try {
      const s = await window.__TAURI_INTERNALS__.invoke("get_state");
      return `ok: onboarded=${s.settings.onboarded} assistant=${s.assistant}`;
    } catch (e) {
      return `REFUSED: ${e?.message ?? e}`;
    }
  });
  console.log(`get_state: ${direct}`);
  if (direct.startsWith("REFUSED")) problems.push(`${name}: get_state ${direct}`);
  if (/could not start|could not show|could not open/i.test(text)) problems.push(`${name}: ${text.slice(0, 300)}`);
  try {
    await main.screenshot({ path: `${out}/${name}.png` });
  } catch (e) {
    console.log(`no screenshot of ${name}: ${e}`);
  }
  return text;
}

// From the start, so errors while opening are seen too.
await main.reload();
await look("first-run");

const click = async (label) => {
  const b = main.getByRole("button", { name: label, exact: true });
  if ((await b.count()) === 0) return false;
  await b.first().click();
  await sleep(500);
  return true;
};
for (let i = 0; i < 3; i++) await click("Next");
if (!(await click("Skip"))) problems.push("onboarding: no Skip button after three Next");
await look("after-onboarding");

await main.reload();
const home = await look("home-after-reload");
if (!/Home/.test(home)) problems.push("Home is not shown after onboarding");

await browser.close().catch(() => {});
if (problems.length) {
  console.log(`\n${problems.length} problem(s):\n- ${problems.join("\n- ")}`);
  process.exit(1);
}
console.log("the installed Winfall opens, onboards and shows Home");
