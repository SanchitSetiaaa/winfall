import { describe, expect, it } from "vitest";
import type { ProviderView, UiEvent } from "./api";
import { EscTwice, assistantText, disclosure, hotkeyFrom, idle, reduce } from "./model";

const run = (events: UiEvent[]) => events.reduce(reduce, idle());

describe("the task view", () => {
  it("follows one task from start to result", () => {
    const v = run([
      { kind: "taskStarted", task: 1, text: "Type hello", sharing: "Notepad", mode: "preview" },
      { kind: "taskState", task: 1, state: "planning" },
      { kind: "step", task: 1, id: "c1", text: "Would type “hello”", status: "planned", detail: null },
      { kind: "reply", task: 1, text: "Planning the typing." },
      { kind: "notice", task: 1, message: "Heads up" },
      { kind: "notice", task: 1, message: "Heads up" },
      { kind: "finished", task: 1, outcome: "done", summary: "Preview finished." },
    ]);
    expect(v.phase).toBe("finished");
    expect(v.sharing).toBe("Notepad");
    expect(v.steps.map((s) => s.text)).toEqual(["Would type “hello”"]);
    expect(v.replies).toEqual(["Planning the typing."]);
    expect(v.notices).toEqual(["Heads up"]);
    expect(v.outcome).toBe("done");
    expect(v.state).toBeNull();
  });

  it("ignores events of another task and updates a step in place", () => {
    const v = run([
      { kind: "taskStarted", task: 2, text: "x", sharing: "Full screen", mode: "guide" },
      { kind: "step", task: 1, id: "old", text: "old", status: "done", detail: null },
      { kind: "finished", task: 1, outcome: "failed", summary: "old" },
      { kind: "step", task: 2, id: "a", text: "Would click", status: "planned", detail: null },
      { kind: "step", task: 2, id: "a", text: "Clicked", status: "done", detail: null },
    ]);
    expect(v.phase).toBe("running");
    expect(v.steps).toEqual([{ id: "a", text: "Clicked", status: "done", detail: null }]);
  });

  it("a new task starts clean", () => {
    const v = run([
      { kind: "taskStarted", task: 1, text: "a", sharing: "A", mode: "do" },
      { kind: "step", task: 1, id: "s", text: "Clicked", status: "done", detail: null },
      { kind: "finished", task: 1, outcome: "stopped", summary: "Stopped." },
      { kind: "taskStarted", task: 2, text: "b", sharing: "B", mode: "preview" },
    ]);
    expect(v.steps).toEqual([]);
    expect(v.outcome).toBeNull();
    expect(v.state).toBe("connecting");
  });
});

describe("Esc twice", () => {
  it("needs two presses within a second, and a third press starts over", () => {
    const e = new EscTwice();
    expect(e.press(0)).toBe(false);
    expect(e.press(1500)).toBe(false);
    expect(e.press(2200)).toBe(true);
    expect(e.press(2300)).toBe(false);
  });
});

describe("hotkeys", () => {
  const key = (code: string, key: string, mods: Partial<Record<"ctrlKey" | "altKey" | "shiftKey" | "metaKey", boolean>>) => ({
    code,
    key,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    metaKey: false,
    ...mods,
  });
  it("records the combination the way the app stores it", () => {
    expect(hotkeyFrom(key("Space", " ", { ctrlKey: true, shiftKey: true }))).toBe("Ctrl+Shift+Space");
    expect(hotkeyFrom(key("KeyW", "W", { altKey: true, shiftKey: true }))).toBe("Alt+Shift+W");
    expect(hotkeyFrom(key("F13", "F13", { metaKey: true }))).toBe("Win+F13");
    expect(hotkeyFrom(key("Digit7", "&", { ctrlKey: true, altKey: true }))).toBe("Ctrl+Alt+7");
  });
  it("waits while only modifiers are down and refuses Esc or no modifier", () => {
    expect(hotkeyFrom(key("ControlLeft", "Control", { ctrlKey: true }))).toBeNull();
    expect(hotkeyFrom(key("Escape", "Escape", { ctrlKey: true }))).toEqual({ error: "Esc is kept for stopping a task." });
    expect(hotkeyFrom(key("KeyA", "a", { shiftKey: true }))).toHaveProperty("error");
    expect(hotkeyFrom(key("Tab", "Tab", { ctrlKey: true }))).toHaveProperty("error");
  });
});

describe("plain words", () => {
  const p = (over: Partial<ProviderView>): ProviderView => ({
    id: "x",
    name: "X",
    vendor: "x",
    keyEnv: null,
    defaultModel: "m",
    keyHint: "",
    company: null,
    scripted: false,
    keySaved: false,
    recipient: null,
    ...over,
  });
  it("say who receives the screen", () => {
    expect(disclosure(p({ scripted: true }))).toContain("Nothing is sent anywhere");
    expect(disclosure(p({}))).toContain("stays on this PC");
    expect(disclosure(p({ recipient: "OpenRouter (passes it to Google)" }))).toContain("OpenRouter (passes it to Google)");
  });
  it("never use the words the person should not need", () => {
    const all = [
      disclosure(p({ scripted: true })),
      disclosure(p({ recipient: "OpenAI" })),
      ...(["starting", "ready", "restarting", "failed", "off"] as const).map((s) => assistantText(s, null).label),
    ].join(" ").toLowerCase();
    for (const jargon of ["brain", "websocket", "dry-run", "dry run", "provider", "spec"]) {
      expect(all).not.toContain(jargon);
    }
  });
});
