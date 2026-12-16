// Screenshots and layout checks of the built UI (dist/) in Chromium, with a
// stand-in for the app behind it: no assistant, no keys, nothing real.
// Used for the README pictures and to check light/dark, the smallest window
// sizes and 200% scaling. Needs Playwright (not a dependency of the app):
//   npm run build && node scripts/screenshots.mjs <output folder>
import { createServer } from "node:http";
import { readFile, mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { extname, join, resolve } from "node:path";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT ?? "playwright");
const dist = resolve(new URL("..", import.meta.url).pathname, "dist");
const out = resolve(process.argv[2] ?? "screenshots");
await mkdir(out, { recursive: true });

const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".png": "image/png" };
const server = createServer(async (req, res) => {
  try {
    const path = join(dist, new URL(req.url, "http://x").pathname);
    if (!path.startsWith(dist)) throw new Error("outside");
    res.writeHead(200, { "content-type": types[extname(path)] ?? "application/octet-stream" });
    res.end(await readFile(path));
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const base = `http://127.0.0.1:${server.address().port}`;

const provider = (id, name, keyEnv, saved, recipient) => ({
  id, name, vendor: id, keyEnv, defaultModel: "", keyHint: "", company: null,
  scripted: id === "demo", keySaved: saved, recipient,
});
const state = (theme, task) => ({
  version: "0.1.0",
  settings: {
    onboarded: true, provider: "openai", model: "", mode: "preview", lastApp: "notepad.exe",
    hotkeyBar: "Alt+Shift+W", hotkeyTalk: "Ctrl+Shift+Space", voice: "off", microphone: null,
    theme, startWithWindows: false,
  },
  providers: [
    provider("openai", "OpenAI", "OPENAI_API_KEY", true, "OpenAI"),
    provider("anthropic", "Anthropic", "ANTHROPIC_API_KEY", false, "Anthropic"),
    provider("demo", "Demo", null, false, null),
  ],
  assistant: "ready", assistantMessage: null, task, realScreen: true, voiceReady: false, voiceNote: null,
});
const apps = [
  { pid: 10, exe: "notepad.exe", name: "Notepad", titles: ["Untitled - Notepad"], icon: null, recommended: true, blocked: null },
  { pid: 11, exe: "msedge.exe", name: "Microsoft Edge", titles: ["New tab"], icon: null, recommended: false, blocked: null },
  { pid: 12, exe: "WindowsTerminal.exe", name: "Terminal", titles: ["PowerShell"], icon: null, recommended: false,
    blocked: "Winfall never shares a terminal." },
];

// The stand-in for Tauri's bridge: answers commands, delivers events.
function bridge({ st, history, apps }) {
  window.__apps = apps;
  const callbacks = new Map();
  const listeners = new Map();
  let next = 1;
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main", windowLabel: "main" } },
    transformCallback(cb) {
      const id = next++;
      callbacks.set(id, cb);
      return id;
    },
    unregisterCallback(id) {
      callbacks.delete(id);
    },
    async invoke(cmd, args) {
      switch (cmd) {
        case "plugin:event|listen":
          listeners.set(args.event, [...(listeners.get(args.event) ?? []), args.handler]);
          return args.handler;
        case "plugin:event|unlisten":
          return null;
        case "get_state":
          return st;
        case "list_apps":
          return window.__apps;
        case "get_history":
          return history;
        case "approval_current":
          return null;
        case "uses_mica":
          return false;
        case "list_microphones":
          return [];
        default:
          return null;
      }
    },
  };
  window.__emit = (event, payload) => {
    for (const id of listeners.get(event) ?? []) callbacks.get(id)?.({ event, id, payload });
  };
}

const history = [
  { at: Date.now() - 60_000, text: "In Notepad, write a short thank-you note to Sam", mode: "do", model: "OpenAI",
    shared: "Notepad", outcome: "done", summary: "Wrote the note in Notepad." },
  { at: Date.now() - 3_600_000, text: "Open Notepad and type hello", mode: "preview", model: "Demo",
    shared: "Notepad", outcome: "done", summary: "Preview finished: 2 steps planned. Nothing was clicked or typed." },
];
const running = [
  { kind: "taskStarted", task: 3, text: "In Notepad, write a short thank-you note to Sam", sharing: "Notepad", mode: "do" },
  { kind: "taskState", task: 3, state: "acting" },
  { kind: "step", task: 3, id: "1", text: "Clicked the document", status: "done", detail: null },
  { kind: "step", task: 3, id: "2", text: "Typed “Dear Sam, thank you for…”", status: "done", detail: null },
  { kind: "taskState", task: 3, state: "waitingForYou" },
];

const browser = await chromium.launch();
const problems = [];
async function shot(name, page, { w, h, scale = 1, theme = "light", task = null, events = [], before }) {
  const ctx = await browser.newContext({ viewport: { width: w, height: h }, deviceScaleFactor: scale, colorScheme: theme });
  const p = await ctx.newPage();
  p.on("pageerror", (e) => problems.push(`${name}: ${e.message}`));
  await p.addInitScript(bridge, { st: state(theme, task), history, apps });
  await p.goto(`${base}/${page}`);
  await p.waitForTimeout(200);
  for (const e of events) await p.evaluate((e) => window.__emit("winfall://event", e), e);
  if (before) await before(p);
  await p.waitForTimeout(300);
  // Nothing may stick out sideways at this size.
  const overflow = await p.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  if (overflow > 0) problems.push(`${name}: ${overflow}px wider than the window`);
  // Every button and field has a name a screen reader can say.
  const unnamed = await p.evaluate(() =>
    [...document.querySelectorAll("button, input, select, textarea, [role=radio], [role=switch]")]
      .filter((el) => el.offsetParent !== null)
      .filter((el) => {
        const labelled = el.getAttribute("aria-label") || el.getAttribute("aria-labelledby") || el.closest("label") ||
          (el.id && document.querySelector(`label[for="${el.id}"]`));
        return !labelled && !(el.textContent ?? "").trim() && !el.getAttribute("title");
      })
      .map((el) => el.outerHTML.slice(0, 80)),
  );
  for (const u of unnamed) problems.push(`${name}: no accessible name: ${u}`);
  await p.screenshot({ path: join(out, `${name}.png`) });
  await ctx.close();
}

const approval = { kind: "approval", id: 1, summary: "Type “Dear Sam, thank you for the lovely flowers.” in Notepad", seconds: 30 };
await shot("home-running", "index.html", { w: 900, h: 760, task: 3, events: running });
await shot("home-running-dark", "index.html", { w: 900, h: 760, theme: "dark", task: 3, events: running });
await shot("home-smallest-200pct", "index.html", { w: 560, h: 480, scale: 2, task: 3, events: running });
await shot("picker", "index.html", {
  w: 900, h: 660,
  before: async (p) => {
    await p.getByRole("button", { name: /choose|notepad/i }).first().click();
  },
});
await shot("picker-full-screen-warning", "index.html", {
  w: 900, h: 660,
  before: async (p) => {
    await p.getByRole("button", { name: /choose|notepad/i }).first().click();
    await p.getByRole("button", { name: /full screen/i }).click();
  },
});
await shot("approval", "approval.html", { w: 480, h: 360, scale: 2, events: [approval], before: (p) => p.waitForTimeout(900) });
await shot("approval-dark", "approval.html", { w: 480, h: 360, scale: 2, theme: "dark", events: [approval] });
await shot("bar", "bar.html", { w: 600, h: 92, scale: 2, task: 3, events: running });
await shot("history", "index.html", {
  w: 900, h: 660,
  before: async (p) => {
    await p.getByRole("button", { name: "History", exact: true }).click();
  },
});
await shot("settings-dark", "index.html", {
  w: 900, h: 660, theme: "dark",
  before: async (p) => {
    await p.getByRole("button", { name: "Settings", exact: true }).click();
  },
});

await browser.close();
server.close();
if (problems.length) {
  console.error(problems.join("\n"));
  process.exit(1);
}
console.log(`Screenshots in ${out}; no layout or label problems found.`);
