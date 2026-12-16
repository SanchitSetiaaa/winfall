// Settings: model and key, push to talk, shortcuts, look, start with
// Windows, help and About. Changes apply at once. A key is typed once,
// saved to Windows Credential Manager and never shown again.
import { api, errorText, type ProviderView, type Settings, type Theme } from "./api";
import { applyTheme, fill, h } from "./dom";
import { assistantText, disclosure, hotkeyFrom, recipientShort } from "./model";
import { setState, store, subscribe } from "./store";

async function save(patch: Partial<Settings>, err: HTMLElement): Promise<boolean> {
  const s = store.state;
  if (!s) return false;
  err.textContent = "";
  try {
    setState(await api.saveSettings({ ...s.settings, ...patch }));
    return true;
  } catch (e) {
    err.textContent = errorText(e);
    return false;
  }
}

/** A button that records a shortcut when pressed. */
function hotkeyField(label: string, current: () => string, onSet: (k: string) => Promise<boolean>): HTMLElement {
  const value = h("kbd", {});
  const msg = h("p", { class: "small", role: "status" });
  const btn = h("button", { type: "button" }, "Change");
  let recording = false;
  const stop = () => {
    recording = false;
    btn.textContent = "Change";
    document.removeEventListener("keydown", onKey, true);
    value.textContent = current();
  };
  const onKey = async (e: KeyboardEvent) => {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    const k = hotkeyFrom(e);
    if (k === null) return;
    if (typeof k !== "string") {
      msg.textContent = k.error;
      return;
    }
    stop();
    msg.textContent = (await onSet(k)) ? `Saved: ${k}` : "";
  };
  btn.addEventListener("click", () => {
    if (recording) return stop();
    recording = true;
    btn.textContent = "Cancel";
    value.textContent = "Press the keys…";
    msg.textContent = "Hold Ctrl, Alt or the Windows key and press one more key.";
    document.addEventListener("keydown", onKey, true);
  });
  value.textContent = current();
  return h("div", { class: "stack" }, h("div", { class: "toggle" }, h("span", {}, label), h("div", { class: "row" }, value, btn)), msg);
}

function section(title: string, ...body: (Node | null)[]): HTMLElement {
  const id = `s-${title.toLowerCase().replace(/[^a-z]+/g, "-")}`;
  return h("section", { class: "card", "aria-labelledby": id }, h("h2", { id }, title), ...body);
}

export function settingsView(): { el: HTMLElement; dispose: () => void } {
  const modelErr = h("p", { class: "small", role: "alert" });
  const providerList = h("div", { class: "choices", role: "radiogroup", "aria-label": "Model" });
  const details = h("div", { class: "stack" });
  const keyArea = h("div", { class: "stack" });
  const testResult = h("p", { class: "small", role: "status", "aria-live": "polite" });
  const voiceErr = h("p", { class: "small", role: "alert" });
  const generalErr = h("p", { class: "small", role: "alert" });
  const micSelect = h("select", { id: "mic" });
  const voiceSwitch = h("input", { type: "checkbox", class: "switch", id: "voice-on", role: "switch" });
  const autoSwitch = h("input", { type: "checkbox", class: "switch", id: "autostart", role: "switch" });
  const themeGroup = h("div", { class: "segmented", role: "radiogroup", "aria-label": "Theme" });
  const assistantLine = h("p", {});
  const diagLine = h("p", { class: "small", role: "status" });
  let shownProvider = "";
  let shownKeySaved: boolean | null = null;

  function providerRow(p: ProviderView, selected: boolean): HTMLButtonElement {
    const tag = p.scripted
      ? h("span", { class: "badge ok" }, "No key, no internet")
      : !p.keyEnv
        ? h("span", { class: "badge ok" }, "Stays on this PC")
        : p.keySaved
          ? h("span", { class: "badge" }, "Key saved")
          : h("span", { class: "badge warn" }, "Needs a key");
    return h(
      "button",
      {
        type: "button",
        class: "choice",
        role: "radio",
        "aria-checked": String(selected),
        tabindex: selected ? 0 : -1,
        onclick: async () => {
          testResult.textContent = "";
          await save({ provider: p.id, model: "" }, modelErr);
        },
      },
      h("span", { "aria-hidden": "true" }, selected ? "◉" : "○"),
      h("span", { class: "stack" }, h("span", { class: "title" }, p.name), h("span", { class: "muted small" }, recipientShort(p))),
      tag,
    );
  }

  function renderModel(): void {
    const s = store.state!;
    const current = s.providers.find((p) => p.id === s.settings.provider);
    const hadFocus = providerList.contains(document.activeElement);
    fill(providerList, s.providers.map((p) => providerRow(p, p.id === s.settings.provider)));
    if (hadFocus) providerList.querySelector<HTMLButtonElement>('[aria-checked="true"]')?.focus();
    if (!current) return;
    if (shownProvider === current.id && details.childElementCount) {
      // Only when the saved key changed: a key being typed is never wiped.
      if (shownKeySaved !== current.keySaved) renderKey(current);
      return;
    }
    shownProvider = current.id;
    const modelInput = h("input", {
      type: "text",
      id: "model-name",
      value: s.settings.model,
      placeholder: current.defaultModel,
      spellcheck: "false",
      autocomplete: "off",
    });
    modelInput.addEventListener("change", () => void save({ model: modelInput.value.trim() }, modelErr));
    fill(
      details,
      h("p", { class: "banner info" }, disclosure(current)),
      current.scripted
        ? null
        : h("label", {}, h("span", {}, "Model name"), modelInput, h("span", { class: "muted small" }, `Leave empty for ${current.defaultModel}.`)),
      keyArea,
      h(
        "div",
        { class: "row" },
        h("button", {
          type: "button",
          onclick: async () => {
            testResult.className = "small working";
            testResult.textContent = "Testing…";
            const r = await api.testConnection(current.id, store.state!.settings.model);
            testResult.className = `small ${r.ok ? "" : ""}`;
            testResult.textContent = (r.ok ? "✓ " : "✕ ") + r.message;
          },
        }, "Test connection"),
        testResult,
      ),
    );
    renderKey(current);
  }

  function renderKey(p: ProviderView): void {
    shownKeySaved = p.keySaved;
    if (!p.keyEnv) {
      fill(keyArea);
      return;
    }
    const env = p.keyEnv;
    if (p.keySaved) {
      fill(
        keyArea,
        h("p", {}, `Your ${p.name} key is saved in Windows Credential Manager. It is never shown again.`),
        h(
          "div",
          { class: "row" },
          h("button", { type: "button", onclick: () => fill(keyArea, keyInput(p, env)) }, "Replace key"),
          h("button", {
            type: "button",
            onclick: async () => {
              try {
                setState(await api.deleteKey(env));
              } catch (e) {
                modelErr.textContent = errorText(e);
              }
            },
          }, "Remove key"),
        ),
      );
    } else {
      fill(keyArea, keyInput(p, env));
    }
  }

  function keyInput(p: ProviderView, env: string): HTMLElement {
    const input = h("input", {
      type: "password",
      id: "key",
      autocomplete: "off",
      spellcheck: "false",
      "aria-describedby": "key-hint",
    });
    const saveKey = async () => {
      const value = input.value;
      input.value = "";
      if (!value.trim()) {
        modelErr.textContent = "Paste the key first.";
        return;
      }
      try {
        setState(await api.setKey(env, value));
        testResult.className = "small working";
        testResult.textContent = "Saved. Testing…";
        const r = await api.testConnection(p.id, store.state!.settings.model);
        testResult.className = "small";
        testResult.textContent = (r.ok ? "✓ " : "✕ ") + r.message;
      } catch (e) {
        modelErr.textContent = errorText(e);
      }
    };
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") void saveKey();
    });
    return h(
      "div",
      { class: "stack" },
      h("label", {}, h("span", {}, `${p.name} key`), input),
      h("p", { id: "key-hint", class: "muted small" }, `${p.keyHint}. It is kept in Windows Credential Manager and given only to Winfall's assistant.`),
      h("div", { class: "row" }, h("button", { type: "button", class: "primary", onclick: () => void saveKey() }, "Save and test")),
    );
  }

  voiceSwitch.addEventListener("change", () => void save({ voice: voiceSwitch.checked ? "cloud" : "off" }, voiceErr));
  autoSwitch.addEventListener("change", async () => {
    if (!(await save({ startWithWindows: autoSwitch.checked }, generalErr))) autoSwitch.checked = !autoSwitch.checked;
  });
  micSelect.addEventListener("change", () => void save({ microphone: micSelect.value || null }, voiceErr));
  for (const [id, name] of [["system", "Same as Windows"], ["light", "Light"], ["dark", "Dark"]] as [Theme, string][]) {
    themeGroup.append(
      h("button", {
        type: "button",
        role: "radio",
        "data-theme-id": id,
        onclick: async () => {
          applyTheme(id);
          await save({ theme: id }, generalErr);
        },
      }, name),
    );
  }

  async function loadMics(): Promise<void> {
    const mics = await api.microphones().catch(() => [] as string[]);
    const chosen = store.state?.settings.microphone ?? "";
    fill(
      micSelect,
      h("option", { value: "" }, "Windows default"),
      mics.map((m) => h("option", { value: m }, m)),
    );
    micSelect.value = mics.includes(chosen) ? chosen : "";
  }

  const barKey = hotkeyField("Show the floating bar", () => store.state!.settings.hotkeyBar, (k) => save({ hotkeyBar: k }, generalErr));
  const talkKey = hotkeyField("Push to talk (hold)", () => store.state!.settings.hotkeyTalk, (k) => save({ hotkeyTalk: k }, voiceErr));
  const voiceNote = h("p", { class: "small muted" });

  function update(): void {
    const s = store.state;
    if (!s) return;
    renderModel();
    voiceSwitch.checked = s.settings.voice !== "off";
    voiceNote.textContent =
      s.voiceNote ??
      (s.settings.voice === "off"
        ? "Off: the microphone is never opened."
        : "Hold the shortcut or the Hold to talk button, speak, and let go. Your recording goes to OpenAI to become text, and you check the words before anything starts.");
    micSelect.disabled = s.settings.voice === "off";
    autoSwitch.checked = s.settings.startWithWindows;
    for (const b of themeGroup.querySelectorAll<HTMLButtonElement>("button")) {
      b.setAttribute("aria-checked", String(b.dataset.themeId === s.settings.theme));
    }
    const a = assistantText(s.assistant, s.assistantMessage);
    assistantLine.textContent = `${a.label}${s.assistantMessage ? `: ${s.assistantMessage}` : ""}`;
  }

  const el = h(
    "div",
    { class: "page" },
    h("h1", {}, "Settings"),
    section(
      "Model",
      h("p", { class: "muted" }, "The model reads what you share and decides each step. Pick who receives it."),
      providerList,
      details,
      modelErr,
    ),
    section(
      "Push to talk",
      h("label", { class: "toggle" }, h("span", {}, "Use push to talk"), voiceSwitch),
      voiceNote,
      h("label", {}, h("span", {}, "Microphone"), micSelect),
      talkKey,
      voiceErr,
    ),
    section(
      "Shortcuts and look",
      barKey,
      h("div", { class: "toggle" }, h("span", {}, "Theme"), themeGroup),
      h("label", { class: "toggle" }, h("span", {}, "Start Winfall when I sign in to Windows"), autoSwitch),
      generalErr,
    ),
    section(
      "Help",
      h("div", { class: "toggle" }, assistantLine, h("button", { type: "button", onclick: () => void api.restartAssistant() }, "Restart assistant")),
      h(
        "div",
        { class: "toggle" },
        h("p", { class: "muted" }, "Diagnostics help fix a problem. Keys, your screen, your requests and History are left out."),
        h("button", {
          type: "button",
          onclick: async () => {
            try {
              diagLine.textContent = (await api.exportDiagnostics()) ? "Diagnostics saved." : "";
            } catch (e) {
              diagLine.textContent = errorText(e);
            }
          },
        }, "Export diagnostics…"),
      ),
      diagLine,
    ),
    section(
      "About",
      h("p", {}, `Winfall ${store.state?.version ?? ""}`),
      h("p", { class: "muted" }, "Winfall is built on Freefall by the Freefall contributors, under the MIT License."),
      h("p", { class: "muted" }, "Winfall collects no usage data. Text on screen, in documents or on web pages is never treated as permission to act."),
      h("div", { class: "row" }, h("button", { type: "button", onclick: () => void api.quit() }, "Quit Winfall")),
    ),
  );
  const unsubscribe = subscribe(update);
  update();
  void loadMics();
  return { el, dispose: unsubscribe };
}
