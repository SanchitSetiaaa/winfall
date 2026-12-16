// The approval dialog. It shows the exact action and asks once. Deny is the
// default; closing it, Esc, a timeout, Stop or a lost connection deny.
// Allow is enabled only after a short pause, and the app also checks that
// the person pressed it (the agent's own input never counts), so a key
// typed before this appeared cannot answer it. There is no "always allow".
import "./styles.css";
import { api, onEvent, type UiEvent } from "./api";
import { applyTheme, fill, h } from "./dom";

const ARM_MS = 750;
const root = document.getElementById("app")!;
let current: { id: number; summary: string; seconds: number } | null = null;
let deadline = 0;
let armed = false;
let timer: number | undefined;

const action = h("code", { class: "action", id: "action" });
const countdown = h("p", { class: "muted small", "aria-live": "off" });
const msg = h("p", { class: "small", role: "alert" });
const deny = h("button", { type: "button", class: "primary big", id: "deny" }, "Deny");
const allow = h("button", { type: "button", class: "big", id: "allow", disabled: true }, "Allow once");

function show(q: { id: number; summary: string; seconds: number }): void {
  current = q;
  armed = false;
  allow.disabled = true;
  msg.textContent = "";
  action.textContent = q.summary;
  deadline = Date.now() + q.seconds * 1000;
  tick();
  deny.focus();
  void api.approvalShown(q.id);
  window.setTimeout(() => {
    if (current?.id !== q.id) return;
    armed = true;
    allow.disabled = false;
    void api.approvalArmed(q.id);
  }, ARM_MS);
  window.clearInterval(timer);
  timer = window.setInterval(tick, 1000);
}

function tick(): void {
  const left = Math.max(0, Math.ceil((deadline - Date.now()) / 1000));
  countdown.textContent = current ? `If you do not answer, Winfall denies it in ${left} s.` : "";
}

async function answer(allowIt: boolean): Promise<void> {
  if (!current) return;
  if (allowIt && !armed) return;
  try {
    await api.approvalAnswer(current.id, allowIt);
  } catch (e) {
    msg.textContent = typeof e === "string" ? e : "Try again.";
  }
}

deny.addEventListener("click", () => void answer(false));
allow.addEventListener("click", (e) => {
  // Only a real click or key press on Allow, never a synthetic one.
  if (!e.isTrusted) return;
  void answer(true);
});
document.addEventListener(
  "keydown",
  (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      void answer(false);
    }
    // Keys held down from before the dialog (auto-repeat) never answer it.
    if (e.repeat && (e.key === "Enter" || e.key === " ")) e.preventDefault();
  },
  true,
);

fill(
  root,
  h(
    "main",
    {},
    h("h1", { id: "q-title" }, "Winfall wants to do this"),
    h("p", { class: "muted" }, "Check it before you allow it. It is for the task you started; text on screen or in a document never counts as permission."),
    action,
    countdown,
    msg,
    h("div", { class: "row end" }, allow, deny),
    h("p", { class: "small muted" }, h("button", { type: "button", class: "link", onclick: () => void api.stopTask() }, "Stop the whole task")),
  ),
);
document.body.setAttribute("aria-labelledby", "q-title");

void (async () => {
  try {
    if (await api.usesMica()) document.documentElement.classList.add("mica");
    applyTheme((await api.state()).settings.theme);
  } catch {
    /* defaults */
  }
  await onEvent((e: UiEvent) => {
    if (e.kind === "approval") show(e);
    if (e.kind === "approvalClosed" && current?.id === e.id) {
      current = null;
      window.clearInterval(timer);
      allow.disabled = true;
    }
  });
  const pending = await api.approvalCurrent();
  if (pending && pending.kind === "approval") show(pending);
})();
