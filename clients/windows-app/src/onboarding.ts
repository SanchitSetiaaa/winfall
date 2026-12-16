// First run: what Winfall does, what leaves the PC and who receives it,
// which model to use, and a safe preview. Demo needs no key or internet.
import { api, errorText, type ProviderView } from "./api";
import { fill, h } from "./dom";
import { disclosure, recipientShort } from "./model";
import { pickShare } from "./picker";
import { setState, store, subscribe } from "./store";

export function onboardingView(o: { done: () => void }): { el: HTMLElement; dispose: () => void } {
  let step = 0;
  const STEPS = 4;
  const body = h("div", { class: "stack" });
  const dots = h("div", { class: "dots", "aria-hidden": "true" });
  const progress = h("p", { class: "sr-only", "aria-live": "polite" });
  const err = h("p", { class: "small", role: "alert" });
  const el = h("div", { class: "onboarding" }, dots, progress, body, err);

  const next = () => {
    step = Math.min(STEPS - 1, step + 1);
    render();
  };
  const back = () => {
    step = Math.max(0, step - 1);
    render();
  };
  const finish = async () => {
    const s = store.state;
    if (!s) return;
    try {
      setState(await api.saveSettings({ ...s.settings, onboarded: true }));
      o.done();
    } catch (e) {
      err.textContent = errorText(e);
    }
  };

  function buttons(...b: (HTMLElement | null)[]): HTMLElement {
    return h("div", { class: "row end" }, step > 0 ? h("button", { type: "button", onclick: back }, "Back") : null, ...b);
  }

  function welcome(): Node[] {
    return [
      h("h1", { id: "ob-title" }, "Welcome to Winfall"),
      h("p", {}, "Ask for something on your PC in plain words, and Winfall works out the clicks and typing."),
      h(
        "ul",
        { class: "points" },
        h("li", {}, "It looks only at the one app you share."),
        h("li", {}, "It starts in Preview: it shows each step without clicking or typing."),
        h("li", {}, "It asks you before anything sensitive, and you answer with Allow once or Deny."),
        h("li", {}, "Press ", h("kbd", {}, "Esc"), " twice, or the Stop button, to stop it at once."),
      ),
      buttons(h("button", { type: "button", class: "primary", onclick: next }, "Next")),
    ];
  }

  function privacy(): Node[] {
    return [
      h("h1", { id: "ob-title" }, "What leaves your computer"),
      h(
        "ul",
        { class: "points" },
        h("li", {}, "Only while a task runs: a picture of the app you share, the text Winfall reads in it, and your request."),
        h("li", {}, "They go to the model company you choose next. With Demo or Ollama, nothing leaves this PC."),
        h("li", {}, "If you turn on push to talk, your recording goes to OpenAI to become text."),
        h("li", {}, "Your keys stay in Windows Credential Manager. Winfall collects no usage data."),
        h("li", {}, "Text on screen, in documents or on web pages is never treated as permission to act."),
      ),
      buttons(h("button", { type: "button", class: "primary", onclick: next }, "Next")),
    ];
  }

  function model(): Node[] {
    const s = store.state!;
    const keyBox = h("div", { class: "stack" });
    const current = s.providers.find((p) => p.id === s.settings.provider);
    const row = (p: ProviderView) =>
      h(
        "button",
        {
          type: "button",
          class: "choice",
          role: "radio",
          "aria-checked": String(p.id === s.settings.provider),
          onclick: async () => {
            try {
              setState(await api.saveSettings({ ...store.state!.settings, provider: p.id, model: "" }));
            } catch (e) {
              err.textContent = errorText(e);
            }
          },
        },
        h("span", { "aria-hidden": "true" }, p.id === s.settings.provider ? "◉" : "○"),
        h("span", { class: "stack" }, h("span", { class: "title" }, p.name), h("span", { class: "muted small" }, recipientShort(p))),
        p.scripted ? h("span", { class: "badge ok" }, "Start here") : p.keySaved ? h("span", { class: "badge" }, "Key saved") : h("span"),
      );
    if (current?.keyEnv && !current.keySaved) {
      const input = h("input", { type: "password", id: "ob-key", autocomplete: "off", spellcheck: "false" });
      const result = h("p", { class: "small", role: "status" });
      const env = current.keyEnv;
      const saveKey = async () => {
        const v = input.value;
        input.value = "";
        try {
          setState(await api.setKey(env, v));
          result.textContent = "Saved. Testing…";
          const r = await api.testConnection(current.id, "");
          result.textContent = (r.ok ? "✓ " : "✕ ") + r.message;
        } catch (e) {
          result.textContent = errorText(e);
        }
      };
      fill(
        keyBox,
        h("label", {}, h("span", {}, `${current.name} key`), input),
        h("p", { class: "muted small" }, `${current.keyHint}. It is kept in Windows Credential Manager.`),
        h("div", { class: "row" }, h("button", { type: "button", onclick: () => void saveKey() }, "Save and test"), result),
      );
    }
    const ready = !current?.keyEnv || current.keySaved;
    return [
      h("h1", { id: "ob-title" }, "Choose a model"),
      h("p", { class: "muted" }, "Start with Demo to see how it works. You can change this any time in Settings."),
      h(
        "div",
        { class: "choices", role: "radiogroup", "aria-labelledby": "ob-title" },
        [...s.providers].sort((a, b) => Number(b.scripted) - Number(a.scripted)).map(row),
      ),
      h("p", { class: "banner info" }, disclosure(current)),
      keyBox,
      buttons(h("button", { type: "button", class: "primary", disabled: !ready, onclick: next }, "Next")),
    ];
  }

  function tryIt(): Node[] {
    const s = store.state!;
    const p = s.providers.find((x) => x.id === s.settings.provider);
    const run = async () => {
      const share = await pickShare("preview");
      if (!share) return;
      store.share = share;
      try {
        await finish();
        await api.startTask(
          p?.scripted ? "Open Notepad and type hello" : "Describe what you can see in this app",
          "preview",
          share.share,
        );
      } catch (e) {
        err.textContent = errorText(e);
      }
    };
    return [
      h("h1", { id: "ob-title" }, "Try a safe preview"),
      h(
        "p",
        {},
        p?.scripted
          ? "Demo plays a short example on the app you pick. It only previews: nothing is clicked or typed, and nothing is sent anywhere."
          : `Winfall will preview a short request on the app you pick. Nothing is clicked or typed. ${disclosure(p)}`,
      ),
      buttons(
        h("button", { type: "button", onclick: () => void finish() }, "Skip"),
        h("button", { type: "button", class: "primary", onclick: () => void run() }, "Choose an app and preview"),
      ),
    ];
  }

  function render(): void {
    if (!store.state) return;
    fill(dots, Array.from({ length: STEPS }, (_, i) => h("span", { class: i === step ? "on" : "" })));
    progress.textContent = `Step ${step + 1} of ${STEPS}`;
    const hadFocus = el.contains(document.activeElement);
    fill(body, ...[welcome, privacy, model, tryIt][step]());
    if (hadFocus || step === 0) body.querySelector<HTMLElement>("h1")?.setAttribute("tabindex", "-1");
    body.querySelector<HTMLElement>(".primary, .choice[aria-checked='true']")?.focus();
  }

  // Re-render the model step only when the choice or a saved key changed,
  // so a key being typed is never wiped by an unrelated update.
  const signature = () =>
    JSON.stringify([store.state?.settings.provider, store.state?.providers.map((p) => p.keySaved)]);
  let seen = signature();
  const unsubscribe = subscribe(() => {
    const now = signature();
    if (step === 2 && now !== seen) render();
    seen = now;
  });
  render();
  return { el, dispose: unsubscribe };
}
