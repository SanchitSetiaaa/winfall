// Pure view logic: the task view built from events, the words the UI uses,
// Esc twice and the hotkey recorder. No DOM here, so it is unit-tested.
import type {
  AssistantStatus,
  Outcome,
  ProviderView,
  StepStatus,
  TaskMode,
  TaskState,
  UiEvent,
} from "./api";

export interface Step {
  id: string;
  text: string;
  status: StepStatus;
  detail: string | null;
}

export interface TaskView {
  id: number | null;
  text: string;
  sharing: string;
  mode: TaskMode;
  phase: "idle" | "running" | "finished";
  state: TaskState | null;
  steps: Step[];
  replies: string[];
  notices: string[];
  outcome: Outcome | null;
  summary: string;
}

export const idle = (): TaskView => ({
  id: null,
  text: "",
  sharing: "",
  mode: "preview",
  phase: "idle",
  state: null,
  steps: [],
  replies: [],
  notices: [],
  outcome: null,
  summary: "",
});

const MAX_STEPS = 200;

/** The task view after one event. Events for another task are ignored. */
export function reduce(v: TaskView, e: UiEvent): TaskView {
  switch (e.kind) {
    case "taskStarted":
      return {
        ...idle(),
        id: e.task,
        text: e.text,
        sharing: e.sharing,
        mode: e.mode,
        phase: "running",
        state: "connecting",
      };
    case "taskState":
      return e.task === v.id && v.phase === "running" ? { ...v, state: e.state } : v;
    case "step": {
      if (e.task !== v.id) return v;
      const step = { id: e.id, text: e.text, status: e.status, detail: e.detail };
      const at = v.steps.findIndex((s) => s.id === e.id);
      const steps = at >= 0 ? v.steps.map((s, i) => (i === at ? step : s)) : [...v.steps, step];
      return { ...v, steps: steps.slice(-MAX_STEPS) };
    }
    case "reply":
      return e.task === v.id ? { ...v, replies: [...v.replies, e.text].slice(-50) } : v;
    case "notice":
      return e.task === v.id && !v.notices.includes(e.message)
        ? { ...v, notices: [...v.notices, e.message] }
        : v;
    case "finished":
      return e.task === v.id
        ? { ...v, phase: "finished", state: null, outcome: e.outcome, summary: e.summary }
        : v;
    default:
      return v;
  }
}

export const MODES: { id: TaskMode; name: string; line: string }[] = [
  { id: "preview", name: "Preview", line: "Shows each step it would take. Nothing is clicked or typed." },
  { id: "guide", name: "Guide me", line: "Explains what to do and points at it. You do the clicking." },
  { id: "do", name: "Do it", line: "Does the steps in the one app you share, without taking over your mouse." },
];

export function stateText(s: TaskState | null): string {
  switch (s) {
    case "connecting":
      return "Getting ready…";
    case "planning":
      return "Working out the steps…";
    case "acting":
      return "Working…";
    case "waitingForYou":
      return "Waiting for your OK";
    case "stopping":
      return "Stopping…";
    default:
      return "";
  }
}

export function assistantText(s: AssistantStatus, message: string | null): { label: string; tone: "ok" | "busy" | "warn" | "bad" } {
  switch (s) {
    case "ready":
      return { label: "Ready", tone: "ok" };
    case "starting":
      return { label: "Getting ready…", tone: "busy" };
    case "restarting":
      return { label: "Restarting…", tone: "busy" };
    case "off":
      return { label: message?.startsWith("Add your") ? "Needs a key" : "Off", tone: "warn" };
    case "failed":
      return { label: "Not working", tone: "bad" };
  }
}

export function outcomeText(o: Outcome): string {
  return o === "done" ? "Finished" : o === "stopped" ? "Stopped" : "Did not finish";
}

export function stepMark(s: StepStatus): string {
  return s === "done" ? "✓" : s === "failed" ? "✕" : "•";
}

/** What leaves the PC with this model, in one sentence. */
export function disclosure(p: ProviderView | undefined): string {
  if (!p) return "";
  if (p.scripted) return "Demo plays a fixed example on this PC. Nothing is sent anywhere and no key is needed.";
  if (!p.recipient) return "Everything stays on this PC: the model runs in Ollama here.";
  return `While a task runs, a picture of what you share, its on-screen text and your request go to ${p.recipient}. Nothing is sent when no task runs.`;
}

/** Who receives it, in a few words, for a list of models. */
export function recipientShort(p: ProviderView): string {
  if (p.scripted) return "A fixed example. Nothing leaves this PC.";
  if (!p.recipient) return "Runs on this PC. Nothing leaves it.";
  return `Sends what you share to ${p.recipient}.`;
}

/** Two of the person's Esc presses within a second. */
export class EscTwice {
  private last = -Infinity;
  press(now: number): boolean {
    const twice = now - this.last <= 1000;
    this.last = twice ? -Infinity : now;
    return twice;
  }
}

const NAMED: Record<string, string> = { " ": "Space", Spacebar: "Space" };

/**
 * A pressed key combination as Winfall stores it ("Ctrl+Shift+Space"), or
 * null while only modifiers are down. Esc is refused (it stops tasks); a
 * combination needs Ctrl, Alt or Win.
 */
export function hotkeyFrom(e: { key: string; code: string; ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean }): string | { error: string } | null {
  if (["Control", "Alt", "Shift", "Meta", "OS"].includes(e.key)) return null;
  if (e.key === "Escape") return { error: "Esc is kept for stopping a task." };
  let key: string | null = null;
  if (/^Key[A-Z]$/.test(e.code)) key = e.code.slice(3);
  else if (/^Digit[0-9]$/.test(e.code)) key = e.code.slice(5);
  else if (/^F([1-9]|1[0-9]|2[0-4])$/.test(e.code)) key = e.code;
  else if (e.code === "Space" || NAMED[e.key]) key = "Space";
  if (!key) return { error: "Use a letter, a number, F1–F24 or Space." };
  if (!e.ctrlKey && !e.altKey && !e.metaKey) return { error: "Hold Ctrl, Alt or the Windows key too." };
  const parts = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Win", key];
  return parts.filter(Boolean).join("+");
}

export function when(at: number, now = Date.now()): string {
  const d = new Date(at * 1000);
  const today = new Date(now);
  const sameDay = d.toDateString() === today.toDateString();
  const time = d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  return sameDay ? `Today, ${time}` : `${d.toLocaleDateString(undefined, { day: "numeric", month: "short" })}, ${time}`;
}
