import "./dev-mock";
import { api, INSTRUCTIONS_MAX, onFinished, onMicTest, type ClaudeFound, type Drivers, type ProviderKind, type Settings } from "./api";

import { loadLanguage, said, statusLabel, t, when } from "./i18n";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const settingsForm = $<HTMLFormElement>("settings");

let settings: Settings;
/** Until the form holds the saved settings nothing is saved: an empty form would overwrite them. */
let loaded = false;

// --- panes -------------------------------------------------------------------
// One pane at a time, like System Settings; the address keeps it (#voice).
const PANES = ["general", "model", "profile", "voice", "privacy", "history"];
function showPane(name: string) {
  const pane = PANES.includes(name) ? name : "general";
  document.querySelectorAll<HTMLElement>("section.pane").forEach((s) => (s.hidden = s.dataset.pane !== pane));
  document.querySelectorAll<HTMLElement>(".pane-link").forEach((a) => a.classList.toggle("on", a.dataset.pane === pane));
  const link = document.querySelector<HTMLElement>(`.pane-link[data-pane="${pane}"]`);
  $("pane-title").textContent = link?.textContent?.replace("!", "").trim() ?? "";
  if (pane === "history") loadHistory();
  if (pane === "profile") loadProfiles();
  if (pane === "model" && loaded) loadDrivers();
}
window.addEventListener("hashchange", () => showPane(location.hash.slice(1)));

// --- permissions -------------------------------------------------------------
function permRow(id: string, granted: boolean) {
  const state = $(`${id}-state`);
  state.textContent = granted ? t("set.allowed") : t("set.notAllowed");
  state.className = `state ${granted ? "ok" : "no"}`;
  $(id).hidden = granted;
}
async function checkPermissions() {
  const p = await api.permissions();
  permRow("perm-screen", p.screen_recording);
  permRow("perm-ax", p.accessibility);
  $("perm-badge").hidden = p.accessibility && p.screen_recording;
}
$("perm-screen").onclick = async () => {
  if (!(await api.requestScreenCapture())) await api.openPrivacy("screen_recording");
};
$("perm-ax").onclick = () => api.openPrivacy("accessibility");
window.addEventListener("focus", checkPermissions);

// --- settings ----------------------------------------------------------------
const field = (name: string) => settingsForm.elements.namedItem(name) as HTMLInputElement | HTMLSelectElement;

function fillSettings(s: Settings) {
  for (const [k, v] of Object.entries(s)) {
    const el = field(k);
    if (!el) continue;
    if (el instanceof HTMLInputElement && el.type === "checkbox") el.checked = Boolean(v);
    else if (Array.isArray(v)) el.value = v.join(", ");
    else el.value = String(v);
  }
  showProviderFields();
  showDriverParts();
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
  s.keep_run_logs = (field("keep_run_logs") as HTMLInputElement).checked;
  s.image_format = str("image_format") as Settings["image_format"];
  s.displays = str("displays") as Settings["displays"];
  s.voice = str("voice") as Settings["voice"];
  s.voice_locale = str("voice_locale");
  // Until the list has come, the select holds only "the system's": keep the saved choice.
  s.mic = micsLoaded ? str("mic") : settings.mic;
  s.wake_word = str("wake_word") as Settings["wake_word"];
  s.mic_gain = Math.max(25, Math.min(400, Math.round(Number(str("mic_gain"))) || 100));
  s.language = str("language") as Settings["language"];
  s.hidden_apps = str("hidden_apps")
    .split(",")
    .map((a) => a.trim())
    .filter(Boolean);
  return s;
}

// --- who uses the Mac ---------------------------------------------------------
function showDriverParts() {
  const claude = field("driver").value === "claude";
  // The orb always works with the model, so its settings always show.
  $("claude-part").hidden = !claude;
}
field("driver").addEventListener("change", showDriverParts);

function claudeRow(id: string, button: string, c: ClaudeFound) {
  const state = $(id);
  // A folder with its own "mydive" wins there over the one for every project.
  const fixable = c.folders.some((f) => !f.shared);
  const linked = c.connected;
  state.textContent = !c.installed
    ? t("set.notFound")
    : linked
      ? t("set.claudeLinked")
      : c.link === "other"
        ? t("set.claudeOther")
        : c.link === "this_app"
          ? t("set.claudeFolders")
          : t("set.claudeNotLinked");
  state.title = c.other ?? "";
  state.className = `state ${linked ? "ok" : c.installed ? "" : "no"}`;
  const b = $(button);
  b.hidden = !c.installed || linked || (c.link === "this_app" && !fixable);
  b.textContent = c.link === "none" ? t("set.connect") : t("set.reconnect");
}

/** Claude Code's folders that run another myDive: each with its command. */
function showFolders(c: ClaudeFound) {
  shownFolders = c.installed ? c.folders.map((f) => f.path) : [];
  const box = $("code-folders");
  box.hidden = !c.installed || !c.folders.length;
  if (box.hidden) return;
  const lines = c.folders.map(
    (f) => `${f.path}: ${f.command}${f.shared ? ` (${t("set.folderShared")})` : ""}`,
  );
  box.textContent = `${t("set.foldersNote")}\n${lines.join("\n")}`;
}

/** Shows what is installed; the first time, picks who uses the Mac from it and saves. */
async function loadDrivers(): Promise<Drivers> {
  const d = await api.detectDrivers();
  const o = $("found-ollama");
  o.textContent = d.ollama.installed
    ? t(d.ollama.running ? "set.ollamaRunning" : "set.ollamaStopped")
    : d.ollama.running
      ? t("set.ollamaAnswers")
      : t("set.notFound");
  o.className = `state ${d.ollama.running ? "ok" : d.ollama.installed ? "" : "no"}`;
  claudeRow("found-code", "connect-code", d.claude_code);
  showFolders(d.claude_code);
  claudeRow("found-app", "connect-app", d.claude_app);
  loadClients();
  if (settings.driver === "auto") {
    // Claude did every everyday task through myDive's tools (docs/experiments.md section 42).
    field("driver").value = d.claude_code.installed || d.claude_app.installed ? "claude" : "model";
    showDriverParts();
    save();
  }
  return d;
}

/** After an update macOS asks the user before it opens the keychain: say what is being waited for. */
async function whenKeychainAnswers<T>(answer: Promise<T>, waiting: () => void): Promise<T> {
  const timer = setTimeout(waiting, 1000);
  try {
    return await answer;
  } finally {
    clearTimeout(timer);
  }
}

/** The programs the user allowed in the orb, each with a button that takes it off. */
async function loadClients() {
  const box = $("clients");
  const list = await whenKeychainAnswers(api.listClients(), () => {
    const row = document.createElement("div");
    row.className = "row text";
    const label = document.createElement("span");
    label.className = "label";
    label.textContent = t("set.keychainWait");
    row.append(label);
    box.replaceChildren(row);
  });
  box.innerHTML = "";
  for (const [name, path] of list) {
    const row = document.createElement("div");
    row.className = "row";
    const label = document.createElement("span");
    label.className = "label";
    const strong = document.createElement("span");
    strong.textContent = name;
    const small = document.createElement("small");
    small.textContent = path;
    label.append(strong, small);
    const b = document.createElement("button");
    b.type = "button";
    b.className = "plain";
    b.textContent = t("set.clientRemove");
    b.onclick = async () => {
      await api.forgetClient(path);
      loadClients();
    };
    row.append(label, b);
    box.append(row);
  }
  if (!list.length) {
    const row = document.createElement("div");
    row.className = "row text";
    const label = document.createElement("span");
    label.className = "label";
    label.textContent = t("set.clientsNone");
    row.append(label);
    box.append(row);
  }
}

/** The Claude Code folders on screen with another myDive: Use this app cleans up only those. */
let shownFolders: string[] = [];

async function connect(target: "code" | "app") {
  const note = $("connect-note");
  note.classList.remove("error");
  try {
    await api.connectClaude(target, target === "code" ? shownFolders : []);
    note.textContent = t(target === "code" ? "set.connectedCode" : "set.connectedApp");
    field("driver").value = "claude";
    showDriverParts();
    save();
  } catch (e) {
    note.textContent = said(String(e));
    note.classList.add("error");
  }
  loadDrivers();
}
$("connect-code").onclick = () => connect("code");
$("connect-app").onclick = () => connect("app");

function showProviderFields() {
  const provider = field("provider").value;
  settingsForm.querySelectorAll<HTMLFieldSetElement>("fieldset[data-for]").forEach((fs) => {
    fs.hidden = !fs.dataset.for!.split(" ").includes(provider);
  });
  refreshKeyState();
}
field("provider").addEventListener("change", showProviderFields);

/** The keychain account of each provider's key, as the store names them. */
const KEY_ACCOUNT: Record<Exclude<ProviderKind, "ollama">, string> = {
  openrouter: "openrouter",
  openai_compat: "openai-compat",
  anthropic: "anthropic",
  google: "google",
};

async function refreshKeyState() {
  const provider = field("provider").value as ProviderKind;
  if (provider === "ollama") return;
  const status = await whenKeychainAnswers(api.keyStatus(), () => {
    $("key-state").textContent = t("set.keychainWait");
  });
  // Another provider was chosen meanwhile: its own call answers.
  if (field("provider").value !== provider) return;
  const account = KEY_ACCOUNT[provider];
  $("key-state").textContent = status[account] ? t("set.keySaved") : t("set.keyNone");
}

async function showWhere(s: Settings) {
  const model = {
    ollama: s.ollama_model,
    openrouter: s.openrouter_model,
    openai_compat: s.openai_model,
    anthropic: s.anthropic_model,
    google: s.google_model,
  }[s.provider];
  const text = t("set.where", { model: model || t("set.noModel"), where: said(await api.dataLocation(s)) });
  $("where").textContent = text;
  $("where-privacy").textContent = text;
}

// Saved as it changes, like System Settings: no Save button. Text is saved shortly after the
// typing stops, on Enter and when the window goes, not only when the field loses focus.
let savedNote: number | undefined;
let typing: number | undefined;
let saving: Promise<void> = Promise.resolve();
function save() {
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
      if (relabel) await relanguage();
      // The value kept, where the field was rounded or clamped (step limit).
      field("max_steps").value = String(next.max_steps);
      field("more_steps").value = String(next.more_steps);
      state.textContent = t("set.saved");
      state.classList.remove("error");
      savedNote = window.setTimeout(() => (state.textContent = ""), 1500);
      showWhere(next);
    } catch (e) {
      // Stays until a save goes through: nothing is saved meanwhile.
      state.textContent = t("set.notSaved", { e: said(String(e)) });
      state.classList.add("error");
    }
  });
}
const isText = (t: EventTarget | null): t is HTMLInputElement =>
  t instanceof HTMLInputElement && t.id !== "api-key" && t.type !== "checkbox";
settingsForm.addEventListener("change", (ev) => {
  if ((ev.target as HTMLElement).id === "api-key") return;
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

$("key-save").onclick = async () => {
  const input = $<HTMLInputElement>("api-key");
  try {
    await api.setApiKey(field("provider").value as ProviderKind, input.value);
    input.value = "";
  } catch (e) {
    $("key-state").textContent = said(String(e));
    return;
  }
  refreshKeyState();
};
$("key-delete").onclick = async () => {
  await api.deleteApiKey(field("provider").value as ProviderKind);
  refreshKeyState();
};

// Runs start from the HUD; the history here follows them.
onFinished(() => loadHistory());

// --- history -----------------------------------------------------------------
async function loadHistory() {
  const list = $("history");
  list.innerHTML = "";
  for (const r of await api.recentRuns()) {
    const li = document.createElement("li");
    li.className = r.status === "done" ? "ok" : "bad";
    const task = document.createElement("span");
    task.textContent = r.task;
    const meta = document.createElement("span");
    meta.className = "muted";
    meta.textContent = `${statusLabel(r.status)} · ${t("set.steps_n", { n: r.steps })} · ${r.wall_s.toFixed(0)} s · ${when(r.started_at)}`;
    li.title = r.message;
    li.append(task, meta);
    list.append(li);
  }
  if (!list.children.length) {
    const empty = document.createElement("li");
    empty.className = "empty";
    empty.textContent = t("set.noRuns");
    list.append(empty);
  }
}

// --- profile -----------------------------------------------------------------
// Profiles are files; the one being edited is the active one, or a new one until it is picked.
let editing: string | null = null;
let profileTyping: number | undefined;
let profileSaving: Promise<void> = Promise.resolve();

function profileNote(text: string, error = false) {
  const el = $("profile-state");
  el.textContent = text;
  el.classList.toggle("error", error);
}

function countChars() {
  const n = [...$<HTMLTextAreaElement>("profile-text").value].length;
  const el = $("profile-count");
  el.textContent = t("set.profileCount", { n, max: INSTRUCTIONS_MAX });
  el.classList.toggle("over", n > INSTRUCTIONS_MAX);
}

async function loadProfiles(select: string | null = settings?.profile ?? null) {
  const list = await api.listProfiles();
  const active = $<HTMLSelectElement>("profile-active");
  active.innerHTML = "";
  const none = new Option(t("set.profileNone"), "");
  active.append(none, ...list.map((p) => new Option(p.name, p.file)));
  active.value = list.some((p) => p.file === select) ? select! : "";
  await editProfile(active.value || null);
}

async function editProfile(file: string | null) {
  editing = file;
  $("profile-edit").hidden = !file;
  if (!file) return;
  const p = await api.readProfile(file);
  $<HTMLInputElement>("profile-name").value = p.name;
  $<HTMLTextAreaElement>("profile-text").value = p.instructions;
  countChars();
}

/** The active profile is a setting: saved with the others, through the same queue. */
async function activate(file: string | null) {
  if (!loaded) return;
  settings.profile = file;
  save();
  await saving;
}

function saveProfile() {
  window.clearTimeout(profileTyping);
  profileTyping = undefined;
  const file = editing;
  if (!file) return;
  const profile = {
    name: $<HTMLInputElement>("profile-name").value.trim() || t("set.profile"),
    instructions: $<HTMLTextAreaElement>("profile-text").value,
  };
  profileSaving = profileSaving.then(async () => {
    try {
      await api.saveProfile(file, profile);
      const option = [...$<HTMLSelectElement>("profile-active").options].find((o) => o.value === file);
      if (option) option.text = profile.name;
      profileNote(t("set.saved"));
    } catch (e) {
      profileNote(t("set.notSaved", { e: said(String(e)) }), true);
    }
  });
}

$("profile-active").addEventListener("change", async () => {
  const file = $<HTMLSelectElement>("profile-active").value || null;
  await activate(file);
  await editProfile(file);
  profileNote("");
});
for (const id of ["profile-name", "profile-text"]) {
  $(id).addEventListener("input", () => {
    if (id === "profile-text") countChars();
    window.clearTimeout(profileTyping);
    profileTyping = window.setTimeout(saveProfile, 700);
  });
  $(id).addEventListener("blur", () => profileTyping !== undefined && saveProfile());
}
$("profile-new").onclick = async () => {
  const file = await api.saveProfile(null, { name: t("set.profileNewName"), instructions: "" });
  await activate(file);
  await loadProfiles(file);
  $<HTMLInputElement>("profile-name").select();
};
// Deleting asks twice, in the button itself: a second click within 4 s confirms.
let deleteArmed: number | undefined;
$("profile-delete").onclick = async () => {
  if (!editing) return;
  const button = $("profile-delete");
  const name = $<HTMLInputElement>("profile-name").value;
  if (deleteArmed === undefined) {
    button.textContent = t("set.profileDeleteAsk");
    profileNote(t("set.profileDeleteWhy", { name }));
    deleteArmed = window.setTimeout(() => {
      deleteArmed = undefined;
      button.textContent = t("set.profileDelete");
      profileNote("");
    }, 4000);
    return;
  }
  window.clearTimeout(deleteArmed);
  deleteArmed = undefined;
  button.textContent = t("set.profileDelete");
  await api.deleteProfile(editing);
  settings.profile = null;
  await loadProfiles(null);
  profileNote(t("set.profileDeleted", { name }));
};
$("profile-export").onclick = async () => {
  if (!editing) return;
  if (profileTyping !== undefined) saveProfile();
  await profileSaving;
  try {
    const path = await api.exportProfile(editing);
    profileNote(t("set.profileExported", { path }));
  } catch (e) {
    profileNote(said(String(e)), true);
  }
};
// The page reads the file the user picks: the app never sees where it was.
$("profile-import").onclick = () => $<HTMLInputElement>("profile-file").click();
$("profile-file").addEventListener("change", async () => {
  const input = $<HTMLInputElement>("profile-file");
  const f = input.files?.[0];
  input.value = "";
  if (!f) return;
  try {
    const file = await api.importProfile(await f.text(), f.name);
    await activate(file);
    await loadProfiles(file);
    profileNote(t("set.profileImported", { name: $<HTMLInputElement>("profile-name").value }));
  } catch (e) {
    profileNote(said(String(e)), true);
  }
});

/** The language changed: the marked text was redone by loadLanguage, the rest is redone here. */
async function relanguage() {
  await loadLanguage();
  showPane(location.hash.slice(1));
  checkPermissions();
  refreshKeyState();
}

// --- microphone ------------------------------------------------------------------
let micsLoaded = false;
let micsFailed = false;
/** The system's inputs in the select; the saved one stays chosen, marked when unplugged. */
async function loadMics() {
  const select = field("mic") as HTMLSelectElement;
  let mics: Awaited<ReturnType<typeof api.listMics>> = [];
  try {
    mics = await api.listMics();
  } catch (e) {
    // Shown where the test reports, so a stuck audio service is not silent.
    const said_ = $("mic-said");
    said_.className = "bad";
    said_.textContent = said(String(e));
    micsFailed = true;
    return;
  }
  // It answers again: the message goes, unless a test has put its own there since.
  if (micsFailed && !testing) {
    $("mic-said").className = "";
    $("mic-said").textContent = t("set.micTestWhy");
  }
  micsFailed = false;
  const chosen = micsLoaded ? select.value : settings.mic;
  const system = mics.find((m) => m.default);
  $("mic-system").textContent = system ? t("set.micSystemNamed", { name: system.name }) : t("set.micSystem");
  select.querySelectorAll("option:not(#mic-system)").forEach((o) => o.remove());
  for (const m of mics) select.add(new Option(m.name, m.uid));
  if (chosen && !mics.some((m) => m.uid === chosen)) select.add(new Option(t("set.micGone"), chosen));
  select.value = chosen;
  micsLoaded = true;
}
const gainValue = () => ($("mic-gain-value").textContent = `${field("mic_gain").value}%`);
field("mic_gain").addEventListener("input", gainValue);
window.addEventListener("focus", () => loaded && loadMics());

let testing = false;
function testEnded() {
  testing = false;
  $("mic-test").textContent = t("set.micTestStart");
  $("mic-level").style.width = "0";
}
$("mic-test").onclick = async () => {
  if (testing) return api.micTestStop();
  const said_ = $("mic-said");
  said_.className = "";
  said_.textContent = t("set.micTestSpeak");
  try {
    await api.micTestStart(
      // Until the list loads the select has only the system's input: test the saved one.
      micsLoaded ? field("mic").value : settings.mic,
      Number(field("mic_gain").value),
      field("voice_locale").value,
      field("wake_word").value as Settings["wake_word"],
    );
    testing = true;
    $("mic-test").textContent = t("set.micTestStop");
  } catch (e) {
    said_.className = "bad";
    said_.textContent = said(String(e));
  }
};
onMicTest((m) => {
  const said_ = $("mic-said");
  switch (m.kind) {
    case "level":
      $("mic-level").style.width = `${Math.round(m.level * 100)}%`;
      return;
    case "words":
      said_.className = m.wake ? "wake" : "heard";
      said_.textContent = m.wake ? `✓ ${m.text}` : `“${m.text}”`;
      said_.title = m.wake ? t("set.micWake") : t("set.micNoWake");
      return;
    case "note":
      // An empty note takes the last one back (the input sends sound again).
      if (said_.className !== "heard" && said_.className !== "wake") {
        said_.className = "";
        said_.textContent = m.text ? said(m.text) : "";
      }
      return;
    case "error":
      said_.className = "bad";
      said_.textContent = said(m.text);
      return;
    case "end":
      return testEnded();
  }
});

async function init() {
  await loadLanguage();
  settings = await api.getSettings();
  fillSettings(settings);
  gainValue();
  loaded = true;
  loadMics();
  showWhere(settings);
  loadDrivers();
  await checkPermissions();
  // A missing permission opens on General, where it is.
  showPane($("perm-badge").hidden ? location.hash.slice(1) : "general");
}
init();
