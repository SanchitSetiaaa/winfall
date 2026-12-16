// The main window's state: what the app reported, the running task built
// from its events, and the person's current choices.
import { api, onEvent, type AppChoice, type Share, type StateView, type UiEvent, type VoiceState } from "./api";
import { idle, reduce, type TaskView } from "./model";

export interface ShareChoice {
  share: Share;
  label: string;
  icon: string | null;
}

export interface Store {
  state: StateView | null;
  task: TaskView;
  share: ShareChoice | null;
  voice: { state: VoiceState; level: number; error: string | null };
  transcript: string | null;
  notice: string | null;
}

export const store: Store = {
  state: null,
  task: idle(),
  share: null,
  voice: { state: "idle", level: 0, error: null },
  transcript: null,
  notice: null,
};

const listeners = new Set<() => void>();

export function subscribe(f: () => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

export function changed(): void {
  for (const f of listeners) f();
}

export function setState(s: StateView): void {
  store.state = s;
  changed();
}

export function shareApp(a: AppChoice): ShareChoice {
  return { share: { kind: "app", pid: a.pid, exe: a.exe, name: a.name }, label: a.name, icon: a.icon };
}

export const SCREEN: ShareChoice = { share: { kind: "screen" }, label: "Full screen", icon: null };

function apply(e: UiEvent): void {
  store.task = reduce(store.task, e);
  switch (e.kind) {
    case "assistant":
      if (store.state) store.state = { ...store.state, assistant: e.status, assistantMessage: e.message };
      break;
    case "taskStarted":
      if (store.state) store.state = { ...store.state, task: e.task };
      store.transcript = null;
      break;
    case "finished":
      if (store.state) store.state = { ...store.state, task: null };
      break;
    case "notice":
      if (e.task === null) store.notice = e.message;
      break;
    case "voice":
      store.voice = { ...store.voice, state: e.state, level: e.state === "idle" ? 0 : store.voice.level };
      if (e.state === "listening") store.voice.error = null;
      break;
    case "voiceLevel":
      store.voice = { ...store.voice, level: e.level };
      break;
    case "voiceError":
      store.voice = { ...store.voice, error: e.message };
      break;
    case "transcript":
      store.transcript = e.text;
      break;
  }
  changed();
}

export async function start(): Promise<void> {
  await onEvent(apply);
  setState(await api.state());
}
