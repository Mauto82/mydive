// The settings as the form shows them, and their saving. The panes read `settings` and `field`,
// and call save(); what the form needs from them comes in `Around`, so it knows none of them.
import { api, type ProviderKind, type Settings } from "../api";
import { said, t } from "../i18n";
import { $ } from "./page";

const settingsForm = $<HTMLFormElement>("settings");

/** What was saved last. */
export let settings: Settings;
/** Until the form holds the saved settings nothing is saved: an empty form would overwrite them. */
export let loaded = false;

export interface Around {
  /** The microphone chosen, or the saved one while the list has not come. */
  mic: () => string;
  /** Another language was saved: the page is redone before it says so. */
  languageChanged: () => Promise<void>;
  saved: (s: Settings) => void;
}
let around: Around;

/** Reads the saved settings into the form; from here on every change is saved. */
export async function openForm(a: Around) {
  around = a;
  settings = await api.getSettings();
  fillSettings(settings);
  loaded = true;
}

export const field = (name: string) => settingsForm.elements.namedItem(name) as HTMLInputElement | HTMLSelectElement;

function fillSettings(s: Settings) {
  for (const [k, v] of Object.entries(s)) {
    const el = field(k);
    if (!el) continue;
    if (el instanceof HTMLInputElement && el.type === "checkbox") el.checked = Boolean(v);
    else if (Array.isArray(v)) el.value = v.join(", ");
    else el.value = String(v);
  }
  showLimitRows();
}

/** At the limit: how many more steps, or for how long alone. */
function showLimitRows() {
  const alone = field("at_limit").value === "alone";
  $("alone-row").hidden = !alone;
  $("more-row").hidden = alone;
}

function readSettings(): Settings {
  const s = { ...settings };
  const str = (k: keyof Settings) => (field(k).value ?? "").trim();
  // Empty until a driver is picked (auto): keep the saved one.
  s.driver = (str("driver") || settings.driver) as Settings["driver"];
  s.provider = str("provider") as ProviderKind;
  s.ollama_host = str("ollama_host");
  s.ollama_model = str("ollama_model");
  s.openrouter_model = str("openrouter_model");
  s.openrouter_eu = (field("openrouter_eu") as HTMLInputElement).checked;
  s.openai_base_url = str("openai_base_url");
  s.openai_model = str("openai_model");
  s.anthropic_model = str("anthropic_model");
  s.google_model = str("google_model");
  s.verify = Number(str("verify"));
  s.confirm = str("confirm") as Settings["confirm"];
  s.max_steps = Math.max(5, Math.min(100, Math.round(Number(str("max_steps"))) || 30));
  const more = Math.round(Number(str("more_steps")));
  s.more_steps = Number.isFinite(more) ? Math.max(0, Math.min(30, more)) : 10;
  s.at_limit = str("at_limit") as Settings["at_limit"];
  s.alone_minutes = Number(str("alone_minutes")) || settings.alone_minutes;
  s.keep_run_logs = (field("keep_run_logs") as HTMLInputElement).checked;
  s.image_format = str("image_format") as Settings["image_format"];
  s.displays = str("displays") as Settings["displays"];
  s.voice = str("voice") as Settings["voice"];
  s.read_aloud = str("read_aloud") as Settings["read_aloud"];
  s.voice_locale = str("voice_locale");
  s.mic = around.mic();
  s.wake_word = str("wake_word") as Settings["wake_word"];
  s.mic_gain = Math.max(25, Math.min(400, Math.round(Number(str("mic_gain"))) || 100));
  s.language = str("language") as Settings["language"];
  s.text_size = str("text_size") as Settings["text_size"];
  s.hidden_apps = str("hidden_apps")
    .split(",")
    .map((a) => a.trim())
    .filter(Boolean);
  return s;
}

// Saved as it changes, like System Settings: no Save button. Text is saved shortly after the
// typing stops, on Enter and when the window goes, not only when the field loses focus.
let savedNote: number | undefined;
let typing: number | undefined;
let saving: Promise<void> = Promise.resolve();
export function save() {
  window.clearTimeout(typing);
  typing = undefined;
  if (!loaded) return;
  // One at a time, in order: a slower earlier save must not land last.
  saving = saving.then(async () => {
    const state = $("settings-state");
    window.clearTimeout(savedNote);
    try {
      const next = readSettings();
      await api.saveSettings(next);
      const relabel = next.language !== settings.language;
      settings = next;
      if (relabel) await around.languageChanged();
      // The value kept, where the field was rounded or clamped (step limit).
      field("max_steps").value = String(next.max_steps);
      field("more_steps").value = String(next.more_steps);
      state.textContent = t("set.saved");
      state.classList.remove("error");
      savedNote = window.setTimeout(() => (state.textContent = ""), 1500);
      around.saved(next);
    } catch (e) {
      // Stays until a save goes through: nothing is saved meanwhile.
      state.textContent = t("set.notSaved", { e: said(e) });
      state.classList.add("error");
    }
  });
}
const isText = (el: EventTarget | null): el is HTMLInputElement =>
  el instanceof HTMLInputElement && el.id !== "api-key" && el.type !== "checkbox";
settingsForm.addEventListener("change", (ev) => {
  if ((ev.target as HTMLElement).id === "api-key") return;
  showLimitRows();
  save();
});
settingsForm.addEventListener("input", (ev) => {
  if (!isText(ev.target)) return;
  window.clearTimeout(typing);
  typing = window.setTimeout(save, 700);
});
settingsForm.addEventListener("keydown", (ev) => {
  if (ev.key === "Enter" && isText(ev.target)) save();
});
// Closing the window hides it: what was being typed is saved first.
const flush = () => typing !== undefined && save();
window.addEventListener("blur", flush);
document.addEventListener("visibilitychange", flush);
settingsForm.addEventListener("submit", (ev) => ev.preventDefault());

/** The active profile is a setting with no field in the form: saved with the others, in the same queue. */
export async function saveProfileChoice(file: string | null) {
  if (!loaded) return;
  settings.profile = file;
  save();
  await saving;
}

/** The app has already taken the deleted profile out of the saved settings. */
export function profileDeleted() {
  settings.profile = null;
}
