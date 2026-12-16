// @vitest-environment jsdom
// The approval window on its own, with the app behind it replaced. The app
// checks every answer again (the person's own input, after the pause); these
// tests check the window never offers a way around that.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UiEvent } from "./api";

const calls: string[] = [];
let listener: ((e: UiEvent) => void) | null = null;
let pending: UiEvent | null = null;

vi.mock("./api", () => ({
  api: {
    usesMica: async () => false,
    state: async () => ({ settings: { theme: "system" } }),
    approvalCurrent: async () => pending,
    approvalShown: async (id: number) => void calls.push(`shown ${id}`),
    approvalArmed: async (id: number) => void calls.push(`armed ${id}`),
    approvalAnswer: async (id: number, allow: boolean) => void calls.push(`answer ${id} ${allow ? "allow" : "deny"}`),
    stopTask: async () => void calls.push("stop"),
  },
  onEvent: async (f: (e: UiEvent) => void) => {
    listener = f;
    return () => {};
  },
}));

const ask: UiEvent = { kind: "approval", id: 7, summary: "Type “Pay the invoice now”", seconds: 30 };

async function open(): Promise<void> {
  document.body.innerHTML = '<div id="app"></div>';
  vi.resetModules();
  await import("./approval");
  // Let the start-up promises settle.
  for (let i = 0; i < 5; i++) await Promise.resolve();
}

const allow = () => document.getElementById("allow") as HTMLButtonElement;
const deny = () => document.getElementById("deny") as HTMLButtonElement;
const settle = async () => {
  for (let i = 0; i < 5; i++) await Promise.resolve();
};

describe("the approval window", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    calls.length = 0;
    listener = null;
    pending = null;
  });
  afterEach(() => vi.useRealTimers());

  it("shows the exact action with Deny focused and Allow locked at first", async () => {
    await open();
    listener!(ask);
    expect(document.getElementById("action")!.textContent).toBe("Type “Pay the invoice now”");
    expect(document.activeElement).toBe(deny());
    expect(allow().disabled).toBe(true);
    expect(calls).toEqual(["shown 7"]);
    expect(document.body.textContent).not.toMatch(/always/i);
  });

  it("unlocks Allow only after the pause, and tells the app when", async () => {
    await open();
    listener!(ask);
    vi.advanceTimersByTime(700);
    expect(allow().disabled).toBe(true);
    vi.advanceTimersByTime(100);
    expect(allow().disabled).toBe(false);
    expect(calls).toEqual(["shown 7", "armed 7"]);
  });

  it("never answers Allow for a click the person did not make", async () => {
    await open();
    listener!(ask);
    vi.advanceTimersByTime(1000);
    allow().click(); // synthetic: isTrusted is false
    allow().dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await settle();
    expect(calls.some((c) => c.includes("allow"))).toBe(false);
  });

  it("denies with Deny, and with Esc", async () => {
    await open();
    listener!(ask);
    deny().click();
    await settle();
    expect(calls.filter((c) => c.startsWith("answer"))).toEqual(["answer 7 deny"]);
    calls.length = 0;
    // Each test loads the window again on the same document, so earlier
    // copies hear this Esc too: every answer must still be Deny.
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await settle();
    const answers = calls.filter((c) => c.startsWith("answer"));
    expect(answers.length).toBeGreaterThan(0);
    expect(answers.every((c) => c === "answer 7 deny")).toBe(true);
  });

  it("ignores a held-down Enter or Space from before it appeared", async () => {
    await open();
    listener!(ask);
    vi.advanceTimersByTime(1000);
    allow().focus();
    for (const key of ["Enter", " "]) {
      const e = new KeyboardEvent("keydown", { key, repeat: true, bubbles: true, cancelable: true });
      allow().dispatchEvent(e);
      expect(e.defaultPrevented).toBe(true);
    }
  });

  it("locks again when the question is closed, and a late timer cannot unlock it", async () => {
    await open();
    listener!(ask);
    listener!({ kind: "approvalClosed", id: 7, approved: false });
    vi.advanceTimersByTime(1000);
    expect(allow().disabled).toBe(true);
    expect(calls).toEqual(["shown 7"]);
  });

  it("shows a question that was already waiting when it opened", async () => {
    pending = ask;
    await open();
    await settle();
    expect(document.getElementById("action")!.textContent).toBe("Type “Pay the invoice now”");
    expect(calls).toEqual(["shown 7"]);
  });

  it("offers Stop for the whole task", async () => {
    await open();
    listener!(ask);
    const stop = [...document.querySelectorAll("button")].find((b) => b.textContent === "Stop the whole task")!;
    stop.click();
    expect(calls).toContain("stop");
  });
});
