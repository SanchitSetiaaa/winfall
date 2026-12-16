// The app's commands and events, typed. Mirrors src-tauri (serde shapes).
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type TaskMode = "preview" | "guide" | "do";
export type Theme = "system" | "light" | "dark";
export type Voice = "off" | "cloud";
export type AssistantStatus = "starting" | "ready" | "restarting" | "failed" | "off";
export type TaskState = "connecting" | "planning" | "acting" | "waitingForYou" | "stopping";
export type StepStatus = "planned" | "done" | "failed";
export type VoiceState = "idle" | "listening" | "transcribing";
export type Outcome = "done" | "stopped" | "failed";

export interface Settings {
  onboarded: boolean;
  provider: string;
  model: string;
  mode: TaskMode;
  lastApp: string | null;
  hotkeyBar: string;
  hotkeyTalk: string;
  voice: Voice;
  microphone: string | null;
  theme: Theme;
  startWithWindows: boolean;
}

export interface ProviderView {
  id: string;
  name: string;
  vendor: string;
  keyEnv: string | null;
  defaultModel: string;
  keyHint: string;
  company: string | null;
  scripted: boolean;
  keySaved: boolean;
  recipient: string | null;
}

export interface StateView {
  version: string;
  settings: Settings;
  providers: ProviderView[];
  assistant: AssistantStatus;
  assistantMessage: string | null;
  task: number | null;
  realScreen: boolean;
  voiceReady: boolean;
  voiceNote: string | null;
}

export type Share =
  | { kind: "app"; pid: number; exe: string; name: string }
  | { kind: "screen" };

export interface AppChoice {
  pid: number;
  exe: string;
  name: string;
  titles: string[];
  icon: string | null;
  recommended: boolean;
  blocked: string | null;
}

export interface HistoryEntry {
  at: number;
  text: string;
  mode: TaskMode;
  model: string;
  shared: string;
  outcome: Outcome;
  summary: string;
}

export interface CheckResult {
  ok: boolean;
  message: string;
}

export type UiEvent =
  | { kind: "assistant"; status: AssistantStatus; message: string | null }
  | { kind: "taskStarted"; task: number; text: string; sharing: string; mode: TaskMode }
  | { kind: "taskState"; task: number; state: TaskState }
  | { kind: "step"; task: number; id: string; text: string; status: StepStatus; detail: string | null }
  | { kind: "reply"; task: number; text: string }
  | { kind: "notice"; task: number | null; message: string }
  | { kind: "finished"; task: number; outcome: Outcome; summary: string }
  | { kind: "approval"; id: number; summary: string; seconds: number }
  | { kind: "approvalClosed"; id: number; approved: boolean }
  | { kind: "voice"; state: VoiceState }
  | { kind: "voiceLevel"; level: number }
  | { kind: "transcript"; text: string }
  | { kind: "voiceError"; message: string };

export const api = {
  state: () => invoke<StateView>("get_state"),
  saveSettings: (settings: Settings) => invoke<StateView>("save_settings", { settings }),
  setKey: (env: string, key: string) => invoke<StateView>("set_key", { env, key }),
  deleteKey: (env: string) => invoke<StateView>("delete_key", { env }),
  testConnection: (provider: string, model: string) =>
    invoke<CheckResult>("test_connection", { provider, model }),
  listApps: () => invoke<AppChoice[]>("list_apps"),
  startTask: (text: string, mode: TaskMode, share: Share) =>
    invoke<number>("start_task", { text, mode, share }),
  stopTask: () => invoke<boolean>("stop_task"),
  approvalCurrent: () => invoke<UiEvent | null>("approval_current"),
  approvalShown: (id: number) => invoke<void>("approval_shown", { id }),
  approvalArmed: (id: number) => invoke<void>("approval_armed", { id }),
  approvalAnswer: (id: number, allow: boolean) => invoke<void>("approval_answer", { id, allow }),
  history: () => invoke<HistoryEntry[]>("get_history"),
  clearHistory: () => invoke<void>("clear_history"),
  exportDiagnostics: () => invoke<boolean>("export_diagnostics"),
  restartAssistant: () => invoke<void>("restart_assistant"),
  microphones: () => invoke<string[]>("list_microphones"),
  voiceStart: () => invoke<void>("voice_start"),
  voiceStop: () => invoke<void>("voice_stop"),
  showWindow: (label: "main" | "bar") => invoke<void>("show_window", { label }),
  hideWindow: () => invoke<void>("hide_window"),
  usesMica: () => invoke<boolean>("uses_mica"),
  quit: () => invoke<void>("quit"),
};

export function onEvent(f: (e: UiEvent) => void): Promise<UnlistenFn> {
  return listen<UiEvent>("winfall://event", (m) => f(m.payload));
}

export function onNavigate(f: (to: string) => void): Promise<UnlistenFn> {
  return listen<string>("winfall://navigate", (m) => f(m.payload));
}

/** An error from a command, as the person should read it. */
export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return "Something went wrong. Try again.";
}
