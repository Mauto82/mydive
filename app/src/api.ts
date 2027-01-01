// Typed wrappers around the Rust commands and events (app/src-tauri/src, checked by pages.rs).
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Notice } from "./i18n";

export type ProviderKind = "ollama" | "openrouter" | "openai_compat" | "anthropic" | "google";

/** Who plans the steps; "auto" until the settings window picks one from what is installed. */
export type Driver = "auto" | "model" | "claude";

export interface Settings {
  driver: Driver;
  provider: ProviderKind;
  ollama_host: string;
  ollama_model: string;
  openrouter_model: string;
  openrouter_eu: boolean;
  openai_base_url: string;
  openai_model: string;
  anthropic_model: string;
  google_model: string;
  verify: number;
  max_steps: number;
  /** At the step limit: more steps per yes (0 stops there), and who judges first. */
  more_steps: number;
  at_limit: "user" | "model" | "alone";
  /** How long a task may go on alone. */
  alone_minutes: number;
  confirm: "risky" | "all";
  keep_run_logs: boolean;
  max_edge: number;
  image_format: "png" | "jpeg";
  displays: "all" | "main";
  hidden_apps: string[];
  voice: "off" | "hold" | "always";
  /** When answers are read aloud. */
  read_aloud: "never" | "if_spoken" | "always";
  voice_locale: string;
  mic: string;
  mic_gain: number;
  wake_word: "my_dive" | "computer";
  language: "auto" | "it" | "en";
  text_size: "normal" | "large" | "larger";
  /** The active profile's file; null: none. */
  profile: string | null;
}

/** What the HUD hears from the voice (voice/session.rs Heard). */
export type Heard =
  | { kind: "listening"; purpose: "hold" | "always" }
  | { kind: "words"; text: string }
  | { kind: "countdown"; text: string; ms: number }
  | { kind: "run"; text: string }
  | { kind: "status"; notice: Notice }
  | { kind: "level"; level: number }
  | { kind: "muted"; on: boolean; notice: Notice | null }
  | { kind: "follow"; on: boolean; ms: number }
  | { kind: "aloud"; on: boolean }
  | { kind: "off" }
  | { kind: "error"; notice: Notice };

/** What drivers.rs found on this Mac. */
export interface ClaudeFound {
  installed: boolean;
  /** "this_app": myDive's server in Claude is this app; "other": another command (in `other`). */
  link: "none" | "this_app" | "other";
  other: string | null;
  /** Claude Code only: folders whose own "mydive" runs something else (drivers.rs Folder). */
  folders: { path: string; command: string; shared: boolean }[];
  /** Linked to this app and no folder runs another myDive (drivers.rs Claude::new). */
  connected: boolean;
}
export interface Drivers {
  ollama: { installed: boolean; running: boolean };
  claude_code: ClaudeFound;
  claude_app: ClaudeFound;
}

export interface Permissions {
  accessibility: boolean;
  screen_recording: boolean;
}

export interface RunRow {
  id: number;
  started_at: string;
  task: string;
  provider: string;
  status: string;
  message: string;
  steps: number;
  wall_s: number;
  input_tokens: number;
  output_tokens: number;
  cost_usd: number;
}

export type AgentEvent =
  | { kind: "started"; provider: string; data_location: string }
  | { kind: "step"; step: number; model_ms: number; actions: string[]; message: string; retries: number }
  | { kind: "verify"; round: number; of: number }
  | { kind: "acted"; step: number; ok: boolean; blocked: boolean }
  | { kind: "note"; text: string }
  | { kind: "stock"; state: "done" | "advancing" | "stuck"; summary: string }
  | { kind: "waiting"; why: Notice }
  | { kind: "guide"; step: number; text: string; action: string; typed: string | null; at: [number, number] | null };

export interface Finished {
  status: string;
  /** The model's words, or why the run ended. */
  message: Notice;
  steps: number;
  wall_s: number;
  input_tokens: number;
  output_tokens: number;
  cost_usd: number;
}

export interface ConfirmRequest {
  id: number;
  /** "action": allow or deny `what`; "resume": go on after the user took the mouse;
   *  "go_on": `what` asks whether to go on (the step limit, a pause in a Claude run);
   *  "question": `what` is the whole question (a program asking to use the Mac, scripts in Blender);
   *  "choice": the model offers `options`, ways to go on, and `what` is its question. */
  kind: "action" | "resume" | "go_on" | "question" | "choice";
  what: Notice;
  options: string[];
}

export interface Profile {
  name: string;
  instructions: string;
}
export interface ProfileEntry {
  file: string;
  name: string;
}
/** The longest instructions the model gets (INSTRUCTIONS_MAX in the core). */
export const INSTRUCTIONS_MAX = 4000;

export const api = {
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  keyStatus: () => invoke<Record<string, boolean>>("key_status"),
  setApiKey: (provider: ProviderKind, key: string) => invoke<void>("set_api_key", { provider, key }),
  deleteApiKey: (provider: ProviderKind) => invoke<void>("delete_api_key", { provider }),
  permissions: () => invoke<Permissions>("permissions"),
  requestScreenCapture: () => invoke<boolean>("request_screen_capture"),
  openPrivacy: (pane: "accessibility" | "screen_recording") => invoke<void>("open_privacy", { pane }),
  dataLocation: (settings: Settings) => invoke<Notice>("data_location", { settings }),
  recentRuns: () => invoke<RunRow[]>("recent_runs"),
  startTask: (task: string, guide = false) => invoke<void>("start_task", { task, guide }),
  guideNext: () => invoke<void>("guide_next"),
  setGuideMode: (on: boolean) => invoke<void>("set_guide_mode", { on }),
  stopTask: () => invoke<void>("stop_task"),
  showSettings: () => invoke<void>("show_settings"),
  voiceHold: (down: boolean) => invoke<void>("voice_hold", { down }),
  voiceCancel: () => invoke<void>("voice_cancel"),
  voiceHush: () => invoke<void>("voice_hush"),
  voiceDrop: () => invoke<void>("voice_drop"),
  hudDrag: () => invoke<void>("hud_drag"),
  hudSide: () => invoke<HudSide | null>("hud_side"),
  hudShows: (rects: [number, number, number, number][], focus = false) =>
    invoke<void>("hud_shows", { rects, focus }),
  listMics: () => invoke<Mic[]>("list_mics"),
  micTestStart: (mic: string, gain: number, locale: string, word: Settings["wake_word"]) =>
    invoke<void>("mic_test_start", { mic, gain, locale, word }),
  micTestStop: () => invoke<void>("mic_test_stop"),
  confirmResponse: (id: number, allow: boolean) => invoke<void>("confirm_response", { id, allow }),
  /** One of the options, other words, or neither to leave it. */
  choiceResponse: (id: number, option: number | null, words: string | null) =>
    invoke<void>("choice_response", { id, option, words }),
  listProfiles: () => invoke<ProfileEntry[]>("list_profiles"),
  readProfile: (file: string) => invoke<Profile>("read_profile", { file }),
  saveProfile: (file: string | null, profile: Profile) => invoke<string>("save_profile", { file, profile }),
  deleteProfile: (file: string) => invoke<void>("delete_profile", { file }),
  importProfile: (text: string, name: string) => invoke<string>("import_profile", { text, name }),
  exportProfile: (file: string) => invoke<string>("export_profile", { file }),
  detectDrivers: () => invoke<Drivers>("detect_drivers"),
  /** `folders`: the Claude Code folders shown with another myDive; only those are cleaned up. */
  connectClaude: (target: "code" | "app", folders: string[] = []) =>
    invoke<void>("connect_claude", { target, folders }),
  /** The programs allowed to use the Mac through myDive: [name, path]. */
  listClients: () => invoke<[string, string][]>("list_clients"),
  forgetClient: (path: string) => invoke<void>("forget_client", { path }),
};

export const onAgentEvent = (f: (e: AgentEvent) => void): Promise<UnlistenFn> =>
  listen<AgentEvent>("agent-event", (e) => f(e.payload));
export const onFinished = (f: (r: Finished) => void): Promise<UnlistenFn> =>
  listen<Finished>("agent-finished", (e) => f(e.payload));
/** The kill switch was pressed, with a run going on or not. */
export const onKillSwitch = (f: () => void): Promise<UnlistenFn> => listen("kill-switch", f);
export const onConfirmRequest = (f: (r: ConfirmRequest) => void): Promise<UnlistenFn> =>
  listen<ConfirmRequest>("confirm-request", (e) => f(e.payload));
/** Which way the HUD opens from the orb: toward the middle of the screen (hud.rs place). */
export type HudSide = { left: boolean; up: boolean };
export const onHudSide = (f: (s: HudSide) => void): Promise<UnlistenFn> =>
  listen<HudSide>("hud-side", (e) => f(e.payload));
export interface Mic {
  uid: string;
  name: string;
  default: boolean;
}
export type MicTested =
  | { kind: "level"; level: number }
  | { kind: "words"; text: string; wake: boolean }
  /** Null takes the last one back. */
  | { kind: "note"; notice: Notice | null }
  | { kind: "error"; notice: Notice }
  | { kind: "end" };
export const onMicTest = (f: (m: MicTested) => void): Promise<UnlistenFn> =>
  listen<MicTested>("mic-test", (e) => f(e.payload));
export const onHeard = (f: (h: Heard) => void): Promise<UnlistenFn> =>
  listen<Heard>("voice", (e) => f(e.payload));
export const onSettingsSaved = (f: (s: Settings) => void): Promise<UnlistenFn> =>
  listen<Settings>("settings-saved", (e) => f(e.payload));
/** `chose`: it was a choice, and `allow` says whether anything was picked. */
export type ConfirmDone = { allow: boolean; chose: boolean };
export const onConfirmDone = (f: (r: ConfirmDone) => void): Promise<UnlistenFn> =>
  listen<ConfirmDone>("confirm-done", (e) => f(e.payload));
