// The main window: onboarding the first time, then Home, History and
// Settings. Esc twice anywhere in the window stops a running task (the
// Windows input hooks catch it everywhere else).
import "./styles.css";
import { api, onNavigate } from "./api";
import { applyTheme, fill, h } from "./dom";
import { EscTwice, assistantText } from "./model";
import { store, subscribe, start, changed } from "./store";
import { homeView } from "./home";
import { historyView } from "./history";
import { settingsView } from "./settings";
import { onboardingView } from "./onboarding";

type Page = "home" | "history" | "settings";
let page: Page = "home";
let mounted: { page: Page | "onboarding"; dispose: () => void } | null = null;

const root = document.getElementById("app")!;
const nav = h("nav", { class: "tabs", "aria-label": "Winfall" });
const status = h("span", { class: "pill", role: "status" });
const main = h("main", { id: "content", tabindex: "-1" });

function tab(id: Page, label: string): HTMLButtonElement {
  return h("button", { class: "tab", type: "button", "data-page": id, onclick: () => go(id) }, label);
}

const top = h(
  "header",
  { class: "top" },
  h("div", { class: "brand" }, h("img", { src: "/icon.png", alt: "" }), "Winfall"),
  nav,
  h("div", { class: "spacer" }),
  status,
);

export function go(p: Page): void {
  page = p;
  render();
  main.focus({ preventScroll: true });
}

function render(): void {
  const s = store.state;
  if (!s) return;
  applyTheme(s.settings.theme);
  const a = assistantText(s.assistant, s.assistantMessage);
  status.className = `pill ${a.tone}`;
  fill(status, h("span", {}, a.label));
  status.setAttribute("aria-label", `Assistant: ${a.label}`);
  const want = s.settings.onboarded ? page : "onboarding";
  nav.hidden = want === "onboarding";
  if (!nav.hidden && nav.childElementCount === 0) {
    nav.append(tab("home", "Home"), tab("history", "History"), tab("settings", "Settings"));
  }
  for (const b of nav.querySelectorAll<HTMLButtonElement>(".tab")) {
    if (b.dataset.page === page) b.setAttribute("aria-current", "page");
    else b.removeAttribute("aria-current");
  }
  if (mounted?.page === want) return;
  mounted?.dispose();
  const view =
    want === "onboarding"
      ? onboardingView({ done: () => go("home") })
      : want === "home"
        ? homeView({ go })
        : want === "history"
          ? historyView()
          : settingsView();
  fill(main, view.el);
  mounted = { page: want, dispose: view.dispose };
}

const esc = new EscTwice();
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && !e.repeat && esc.press(performance.now()) && store.state?.task !== null) {
    void api.stopTask();
  }
});

async function boot(): Promise<void> {
  fill(root, h("div", { class: "app" }, top, main));
  fill(main, h("p", { class: "muted working", role: "status" }, "Opening Winfall…"));
  try {
    if (await api.usesMica()) document.documentElement.classList.add("mica");
  } catch {
    /* no Mica: the page paints its own background */
  }
  subscribe(render);
  await onNavigate((to) => {
    if (to === "settings" || to === "home" || to === "history") go(to);
  });
  try {
    await start();
  } catch {
    fill(
      main,
      h(
        "div",
        { class: "banner bad", role: "alert" },
        h("p", { class: "grow" }, "Winfall could not open its settings. Quit Winfall from the tray and open it again."),
      ),
    );
  }
  changed();
}

void boot();
