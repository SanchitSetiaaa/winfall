// Home: the task box, what to share, the mode, Start and a Stop that is
// always on screen, the live steps and the result.
import { api, errorText, type TaskMode } from "./api";
import { fill, h, icon } from "./dom";
import { MODES, disclosure, outcomeText, stateText, stepMark } from "./model";
import { pickShare } from "./picker";
import { SCREEN, changed, store, subscribe } from "./store";

export function homeView(nav: { go: (p: "home" | "history" | "settings") => void }): {
  el: HTMLElement;
  dispose: () => void;
} {
  const text = h("textarea", {
    id: "task-text",
    rows: 3,
    maxlength: 4000,
    placeholder: "For example: In Notepad, write a short thank-you note to Sam.",
    "aria-describedby": "task-hint",
  });
  const hint = h("p", { id: "task-hint", class: "muted small" }, "Ask in plain words. Winfall only looks at what you share.");
  const shareBtn = h("button", { type: "button", class: "share-button", "aria-haspopup": "dialog" });
  const modeGroup = h("div", { class: "segmented", role: "radiogroup", "aria-label": "Mode" });
  const modeLine = h("p", { class: "muted small", id: "mode-line" });
  const demoNote = h("div", { class: "banner info", hidden: true },
    h("p", { class: "grow" }, "You are using Demo: it plays a fixed example and only previews. Choose a model in Settings to do real tasks."),
  );
  const startBtn = h("button", { type: "button", class: "primary big", id: "start" }, "Start");
  const stopBtn = h(
    "button",
    { type: "button", class: "danger big stop", id: "stop", "aria-keyshortcuts": "Escape Escape" },
    "Stop",
  );
  const talkBtn = h("button", { type: "button", class: "big", id: "talk", hidden: true }, "Hold to talk");
  const formError = h("p", { class: "small", role: "alert", id: "form-error" });
  const voiceRow = h("div", { class: "stack", hidden: true });
  const meter = h("div", { class: "meter", role: "meter", "aria-label": "Microphone level", "aria-valuemin": 0, "aria-valuemax": 100 }, h("div"));
  const voiceText = h("p", { class: "small", "aria-live": "polite" });
  voiceRow.append(meter, voiceText);

  const assistantBanner = h("div", { class: "banner", hidden: true, role: "status" });
  const progress = h("section", { class: "card", hidden: true, "aria-labelledby": "progress-title" });
  const disclosureLine = h("p", { class: "muted small" });

  let mode: TaskMode = store.state?.settings.mode ?? "preview";

  for (const m of MODES) {
    modeGroup.append(
      h("button", {
        type: "button",
        role: "radio",
        "data-mode": m.id,
        onclick: () => {
          mode = m.id;
          formError.textContent = "";
          update();
        },
        onkeydown: (e: Event) => arrowKeys(e as KeyboardEvent),
      }, m.name),
    );
  }

  function arrowKeys(e: KeyboardEvent): void {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    const i = MODES.findIndex((m) => m.id === mode);
    const next = MODES[(i + (e.key === "ArrowRight" ? 1 : MODES.length - 1)) % MODES.length];
    mode = next.id;
    update();
    modeGroup.querySelector<HTMLButtonElement>(`[data-mode="${next.id}"]`)?.focus();
    e.preventDefault();
  }

  shareBtn.addEventListener("click", async () => {
    const picked = await pickShare(mode);
    if (picked) {
      store.share = picked;
      formError.textContent = "";
      changed();
    }
  });

  async function startTask(): Promise<void> {
    const s = store.state;
    if (!s) return;
    formError.textContent = "";
    const t = text.value.trim();
    if (!t) {
      formError.textContent = "Type what you want done first.";
      text.focus();
      return;
    }
    const provider = s.providers.find((p) => p.id === s.settings.provider);
    const scripted = provider?.scripted ?? false;
    if (!store.share) {
      const picked = await pickShare(mode);
      if (!picked) return;
      store.share = picked;
    }
    if (mode === "do" && !scripted && store.share.share.kind === "screen") {
      formError.textContent = "To let Winfall act, share one app. Full screen is for Preview and Guide me only.";
      return;
    }
    try {
      await api.startTask(t, mode, store.share.share);
    } catch (e) {
      formError.textContent = errorText(e);
    }
  }

  startBtn.addEventListener("click", () => void startTask());
  text.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      void startTask();
    }
  });
  stopBtn.addEventListener("click", () => void api.stopTask());

  // Hold to talk: the microphone is open only while the button is held.
  let talking = false;
  const talkDown = async (e: Event) => {
    e.preventDefault();
    if (talking) return;
    talking = true;
    try {
      await api.voiceStart();
    } catch (err) {
      talking = false;
      store.voice.error = errorText(err);
      changed();
    }
  };
  const talkUp = () => {
    if (!talking) return;
    talking = false;
    void api.voiceStop();
  };
  talkBtn.addEventListener("pointerdown", talkDown);
  talkBtn.addEventListener("pointerup", talkUp);
  talkBtn.addEventListener("pointerleave", talkUp);
  talkBtn.addEventListener("keydown", (e) => {
    if ((e.key === " " || e.key === "Enter") && !e.repeat) void talkDown(e);
  });
  talkBtn.addEventListener("keyup", (e) => {
    if (e.key === " " || e.key === "Enter") talkUp();
  });
  window.addEventListener("blur", talkUp);

  const composer = h(
    "section",
    { class: "card composer", "aria-labelledby": "ask-title" },
    h("h2", { id: "ask-title" }, "What should Winfall do?"),
    h("label", {}, h("span", { class: "sr-only" }, "Your request"), text),
    hint,
    voiceRow,
    h("div", { class: "row" }, h("span", { class: "muted" }, "Share:"), shareBtn),
    h("div", { class: "stack" }, h("div", { class: "row" }, h("span", { class: "muted", id: "mode-label" }, "Mode:"), modeGroup), modeLine),
    demoNote,
    disclosureLine,
    formError,
    h("div", { class: "actions" }, startBtn, talkBtn, h("div", { class: "spacer" }), stopBtn),
    h("p", { class: "muted small" }, "Press ", h("kbd", {}, "Esc"), " twice at any time to stop."),
  );

  function renderProgress(): void {
    const t = store.task;
    progress.hidden = t.phase === "idle";
    if (t.phase === "idle") return;
    const running = t.phase === "running";
    const steps = h(
      "ol",
      { class: "steps", "aria-label": "Steps" },
      t.steps.map((s) =>
        h(
          "li",
          { class: s.status },
          h("span", { class: "mark", "aria-hidden": "true" }, stepMark(s.status)),
          h(
            "span",
            {},
            h("span", { class: "sr-only" }, s.status === "planned" ? "Planned: " : s.status === "done" ? "Done: " : "Not done: "),
            s.text,
            s.detail ? h("span", { class: "muted small" }, ` — ${s.detail}`) : null,
          ),
        ),
      ),
    );
    const finished =
      t.phase === "finished" && t.outcome
        ? h(
            "div",
            {
              class: `banner ${t.outcome === "done" ? "ok" : t.outcome === "stopped" ? "warn" : "bad"}`,
              role: "status",
            },
            h(
              "div",
              { class: "grow stack" },
              h("h3", {}, outcomeText(t.outcome)),
              h("p", {}, t.summary),
            ),
            h("button", { type: "button", onclick: () => {
              store.task = { ...store.task, phase: "idle" };
              changed();
              text.focus();
            } }, "New task"),
          )
        : null;
    fill(
      progress,
      h(
        "div",
        { class: "row" },
        h("h2", { id: "progress-title" }, running ? "Working on it" : "Result"),
        h("div", { class: "spacer" }),
        h("span", { class: "sharing", title: "What Winfall can see" }, "Sharing: ", t.sharing),
      ),
      h("p", { class: "muted" }, `“${t.text}” · ${MODES.find((m) => m.id === t.mode)?.name ?? ""}`),
      running ? h("p", { class: "working", role: "status", "aria-live": "polite" }, stateText(t.state)) : null,
      t.state === "waitingForYou"
        ? h("div", { class: "banner warn" }, h("p", { class: "grow" }, "Winfall is asking before it continues. Answer in the “Winfall needs your OK” window."))
        : null,
      t.steps.length ? steps : running ? h("p", { class: "muted" }, "No steps yet.") : null,
      // The last reply is often the summary itself: show it once.
      (t.phase === "finished" && t.replies.at(-1) === t.summary ? t.replies.slice(0, -1) : t.replies).map((r) =>
        h("p", { class: "reply" }, r),
      ),
      t.notices
        .filter((n) => !(t.phase === "finished" && n === t.summary))
        .map((n) => h("div", { class: "banner warn", role: "alert" }, h("p", { class: "grow" }, n))),
      finished,
    );
  }

  function update(): void {
    const s = store.state;
    if (!s) return;
    const provider = s.providers.find((p) => p.id === s.settings.provider);
    const running = s.task !== null;
    for (const b of modeGroup.querySelectorAll<HTMLButtonElement>("button")) {
      const on = b.dataset.mode === mode;
      b.setAttribute("aria-checked", String(on));
      b.tabIndex = on ? 0 : -1;
      b.disabled = running;
    }
    modeLine.textContent = MODES.find((m) => m.id === mode)?.line ?? "";
    demoNote.hidden = !provider?.scripted;
    disclosureLine.textContent = disclosure(provider);
    const share = store.share;
    fill(
      shareBtn,
      share ? icon(share.icon) : null,
      share ? share.label : "Choose an app…",
      share?.share.kind === "screen" ? h("span", { class: "badge warn" }, "Everything on screen") : null,
    );
    shareBtn.setAttribute("aria-label", share ? `Sharing ${share.label}. Change` : "Choose what Winfall can see");
    shareBtn.disabled = running;
    startBtn.disabled = running || s.assistant === "failed";
    text.disabled = running;
    stopBtn.disabled = !running;
    talkBtn.hidden = !s.voiceReady;
    talkBtn.disabled = running;

    // Voice
    const v = store.voice;
    voiceRow.hidden = v.state === "idle" && !v.error && !store.transcript;
    (meter.firstElementChild as HTMLElement).style.width = `${Math.round(Math.min(1, v.level * 1.6) * 100)}%`;
    meter.setAttribute("aria-valuenow", String(Math.round(v.level * 100)));
    meter.hidden = v.state !== "listening";
    voiceText.textContent =
      v.state === "listening"
        ? "Listening… let go when you are done."
        : v.state === "transcribing"
          ? "Turning your words into text…"
          : v.error
            ? v.error
            : store.transcript
              ? "Check the words above, then press Start."
              : "";
    if (store.transcript !== null) {
      text.value = store.transcript;
      store.transcript = null;
      text.focus();
    }

    // The assistant's own state, when it is not ready.
    const msg = s.assistantMessage;
    assistantBanner.hidden = s.assistant === "ready";
    if (!assistantBanner.hidden) {
      assistantBanner.className = `banner ${s.assistant === "failed" ? "bad" : s.assistant === "off" ? "warn" : "info"}`;
      fill(
        assistantBanner,
        h("p", { class: `grow ${s.assistant === "starting" || s.assistant === "restarting" ? "working" : ""}` },
          msg ?? (s.assistant === "starting" ? "Getting ready…" : "Winfall's assistant is not running."),
        ),
        s.assistant === "off" ? h("button", { type: "button", onclick: () => nav.go("settings") }, "Open Settings") : null,
        s.assistant === "failed" ? h("button", { type: "button", onclick: () => void api.restartAssistant() }, "Try again") : null,
      );
    }
    if (store.notice) {
      formError.textContent = store.notice;
      store.notice = null;
    }
    if (!s.realScreen && !document.getElementById("test-build")) {
      composer.prepend(
        h("div", { class: "banner info", id: "test-build" },
          h("p", { class: "grow" }, "Test build: screen sharing is simulated, so nothing on this computer is seen or touched."),
        ),
      );
    }
    renderProgress();
  }

  const el = h("div", { class: "page" }, assistantBanner, composer, progress);
  const unsubscribe = subscribe(update);
  update();
  queueMicrotask(() => text.focus());
  return { el, dispose: () => { unsubscribe(); window.removeEventListener("blur", talkUp); } };
}

export { SCREEN };
