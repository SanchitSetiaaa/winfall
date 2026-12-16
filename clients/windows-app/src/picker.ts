// Choose what Winfall can see: one app (recommended), or the full screen
// after a clear warning and an explicit confirmation.
import { api, type AppChoice, type TaskMode } from "./api";
import { fill, h, icon } from "./dom";
import { SCREEN, shareApp, type ShareChoice } from "./store";

export function pickShare(mode: TaskMode): Promise<ShareChoice | null> {
  return new Promise((resolve) => {
    const list = h("div", { class: "choices", role: "listbox", "aria-label": "Open apps" });
    const status = h("p", { class: "muted working", role: "status" }, "Looking for open apps…");
    const screenWarning = h("div", { class: "banner warn", hidden: true, role: "alert" });
    const understand = h("input", { type: "checkbox", id: "understand" });
    const screenConfirm = h("button", { type: "button", class: "danger", disabled: true }, "Share full screen");
    const dialog = h("dialog", { "aria-labelledby": "picker-title", "aria-describedby": "picker-desc" });

    const done = (v: ShareChoice | null) => {
      dialog.close();
      dialog.remove();
      resolve(v);
    };
    dialog.addEventListener("cancel", (e) => {
      e.preventDefault();
      done(null);
    });

    function row(a: AppChoice): HTMLButtonElement {
      return h(
        "button",
        {
          type: "button",
          class: "choice",
          role: "option",
          disabled: a.blocked !== null,
          "aria-selected": "false",
          title: a.blocked ?? a.titles.join("\n"),
          onclick: () => done(shareApp(a)),
        },
        icon(a.icon) ?? h("span", { class: "app-icon", "aria-hidden": "true" }),
        h(
          "span",
          { class: "stack" },
          h("span", { class: "title" }, a.name),
          h("span", { class: "muted small" }, a.blocked ?? a.titles.slice(0, 2).join(" · ")),
        ),
        a.recommended ? h("span", { class: "badge" }, "Suggested") : h("span"),
      );
    }

    async function load(): Promise<void> {
      status.hidden = false;
      fill(list);
      let apps: AppChoice[] = [];
      try {
        apps = await api.listApps();
      } catch {
        apps = [];
      }
      status.hidden = apps.length > 0;
      status.classList.remove("working");
      status.textContent = apps.length ? "" : "No open apps were found. Open the app you want help with, then press Refresh.";
      fill(list, apps.map(row));
      const first = list.querySelector<HTMLButtonElement>(".choice:not(:disabled)");
      first?.focus();
    }

    understand.addEventListener("change", () => {
      screenConfirm.disabled = !understand.checked;
    });
    screenConfirm.addEventListener("click", () => done(SCREEN));

    fill(
      screenWarning,
      h(
        "div",
        { class: "grow stack" },
        h("h3", {}, "Share everything on your screen?"),
        h(
          "p",
          {},
          "Winfall would see every app, message and notification on your main screen, not just one app. ",
          mode === "do"
            ? "Do it needs one app, so full screen only previews or guides."
            : "Use it only when one app is not enough.",
        ),
        h("label", { class: "row" }, understand, h("span", {}, "I understand everything on screen can be seen")),
        h("div", { class: "row end" }, screenConfirm),
      ),
    );

    fill(
      dialog,
      h(
        "div",
        { class: "stack" },
        h("h2", { id: "picker-title" }, "What should Winfall see?"),
        h("p", { id: "picker-desc", class: "muted" }, "Pick one app. Winfall sees only that app, and can act only inside it."),
        status,
        list,
        h(
          "div",
          { class: "row" },
          h("button", { type: "button", onclick: () => void load() }, "Refresh"),
          h("button", {
            type: "button",
            class: "link",
            onclick: () => {
              screenWarning.hidden = false;
              understand.focus();
            },
          }, "Share full screen instead…"),
          h("div", { class: "spacer" }),
          h("button", { type: "button", onclick: () => done(null) }, "Cancel"),
        ),
        screenWarning,
      ),
    );
    document.body.append(dialog);
    dialog.showModal();
    void load();
  });
}
