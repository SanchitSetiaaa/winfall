// History: what was asked, with which model, what was shared and how it
// ended. Kept on this PC only; clearable.
import { api, errorText, type HistoryEntry } from "./api";
import { fill, h } from "./dom";
import { MODES, outcomeText, when } from "./model";
import { subscribe, store } from "./store";

export function historyView(): { el: HTMLElement; dispose: () => void } {
  const list = h("ul", { class: "history", "aria-label": "Past tasks" });
  const msg = h("p", { class: "small", role: "status" });
  const clear = h("button", { type: "button" }, "Clear history");
  let lastTask: number | null = store.state?.task ?? null;

  function entry(e: HistoryEntry): HTMLElement {
    const tone = e.outcome === "done" ? "ok" : e.outcome === "stopped" ? "warn" : "bad";
    return h(
      "li",
      { class: "card" },
      h(
        "div",
        { class: "row" },
        h("h3", {}, e.text),
        h("div", { class: "spacer" }),
        h("span", { class: `badge ${tone}` }, outcomeText(e.outcome)),
      ),
      h("p", {}, e.summary),
      h(
        "p",
        { class: "muted small" },
        `${when(e.at)} · ${MODES.find((m) => m.id === e.mode)?.name ?? e.mode} · ${e.model} · Shared: ${e.shared}`,
      ),
    );
  }

  async function load(): Promise<void> {
    let items: HistoryEntry[] = [];
    try {
      items = await api.history();
    } catch (e) {
      msg.textContent = errorText(e);
    }
    clear.disabled = items.length === 0;
    fill(
      list,
      items.length
        ? items.map(entry)
        : h("li", { class: "card" }, h("p", { class: "muted" }, "Nothing here yet. Tasks you run appear here, newest first.")),
    );
  }

  clear.addEventListener("click", async () => {
    if (!confirmClear.open) confirmClear.showModal();
  });
  const confirmClear = h(
    "dialog",
    { "aria-labelledby": "clear-title" },
    h(
      "div",
      { class: "stack" },
      h("h2", { id: "clear-title" }, "Clear history?"),
      h("p", {}, "Every past task is removed from this PC. This cannot be undone."),
      h(
        "div",
        { class: "row end" },
        h("button", { type: "button", onclick: () => confirmClear.close() }, "Cancel"),
        h("button", {
          type: "button",
          class: "danger",
          onclick: async () => {
            confirmClear.close();
            try {
              await api.clearHistory();
              msg.textContent = "History cleared.";
            } catch (e) {
              msg.textContent = errorText(e);
            }
            await load();
          },
        }, "Clear"),
      ),
    ),
  );

  const el = h(
    "div",
    { class: "page" },
    h("div", { class: "row" }, h("h1", {}, "History"), h("div", { class: "spacer" }), clear),
    h("p", { class: "muted" }, "Kept on this PC only."),
    msg,
    list,
    confirmClear,
  );
  // A task that finishes while History is open appears.
  const unsubscribe = subscribe(() => {
    const t = store.state?.task ?? null;
    if (lastTask !== null && t === null) void load();
    lastTask = t;
  });
  void load();
  return { el, dispose: unsubscribe };
}
