// The floating bar: type a request, Start or Stop, and see what is shared.
// It shares the suggested app (named on the bar before Start); Change opens
// the main window to pick another.
import "./styles.css";
import { api, errorText, onEvent, type AppChoice, type StateView } from "./api";
import { applyTheme, fill, h, icon } from "./dom";
import { EscTwice, MODES, idle, reduce, stateText } from "./model";

const root = document.getElementById("app")!;
const input = h("input", { type: "text", id: "bar-text", "aria-label": "What should Winfall do?", placeholder: "Ask Winfall…", maxlength: 4000 });
const go = h("button", { type: "button", class: "primary" }, "Start");
const stop = h("button", { type: "button", class: "danger" }, "Stop");
const status = h("div", { class: "bar-status small", role: "status", "aria-live": "polite" });
let state: StateView | null = null;
let task = idle();
let suggested: AppChoice | null = null;
let error = "";

async function refreshSuggestion(): Promise<void> {
  try {
    const apps = await api.listApps();
    suggested = apps.find((a) => a.recommended) ?? null;
  } catch {
    suggested = null;
  }
  render();
}

function render(): void {
  if (!state) return;
  applyTheme(state.settings.theme);
  const running = state.task !== null;
  go.hidden = running;
  stop.hidden = !running;
  input.disabled = running;
  const mode = MODES.find((m) => m.id === state!.settings.mode)?.name ?? "Preview";
  if (running) {
    fill(status, h("span", { class: "working" }, stateText(task.state) || "Working…"), h("span", { class: "muted" }, `Sharing ${task.sharing}`), h("div", { class: "spacer" }), h("span", { class: "muted" }, "Esc twice stops"));
  } else if (error) {
    fill(status, h("span", {}, error), h("div", { class: "spacer" }), openBtn());
  } else if (task.phase === "finished") {
    fill(status, h("span", {}, task.summary), h("div", { class: "spacer" }), openBtn());
  } else {
    fill(
      status,
      suggested ? icon(suggested.icon) : null,
      h("span", {}, suggested ? `Shares ${suggested.name} · ${mode}` : "Open the app you want help with"),
      h("button", { type: "button", class: "link", onclick: () => void api.showWindow("main") }, "Change"),
      h("div", { class: "spacer" }),
      openBtn(),
    );
  }
}

function openBtn(): HTMLButtonElement {
  return h("button", { type: "button", class: "link", onclick: () => void api.showWindow("main") }, "Open Winfall");
}

async function start(): Promise<void> {
  error = "";
  const text = input.value.trim();
  if (!text) return;
  if (!suggested || !state) {
    error = "Open the app you want help with, or use the main window.";
    return render();
  }
  try {
    await api.startTask(text, state.settings.mode, { kind: "app", pid: suggested.pid, exe: suggested.exe, name: suggested.name });
    input.value = "";
  } catch (e) {
    error = errorText(e);
    render();
  }
}

go.addEventListener("click", () => void start());
stop.addEventListener("click", () => void api.stopTask());
input.addEventListener("keydown", (e) => {
  if (e.key === "Enter") void start();
});
const esc = new EscTwice();
document.addEventListener("keydown", (e) => {
  if (e.key !== "Escape" || e.repeat) return;
  if (esc.press(performance.now()) && state?.task !== null) void api.stopTask();
});
window.addEventListener("focus", () => {
  error = "";
  void refreshSuggestion();
  input.focus();
});

fill(
  root,
  h(
    "div",
    { class: "bar-shell", "data-tauri-drag-region": "" },
    input,
    h("div", { class: "row" }, go, stop, h("button", { type: "button", "aria-label": "Hide the bar", title: "Hide", onclick: () => void api.hideWindow() }, "✕")),
    status,
  ),
);

void (async () => {
  await onEvent((e) => {
    task = reduce(task, e);
    if (state && e.kind === "taskStarted") state = { ...state, task: e.task };
    if (state && e.kind === "finished") state = { ...state, task: null };
    if (state && e.kind === "assistant") state = { ...state, assistant: e.status, assistantMessage: e.message };
    render();
  });
  state = await api.state();
  await refreshSuggestion();
  input.focus();
})();
