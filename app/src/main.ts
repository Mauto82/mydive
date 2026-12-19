import { api, onFinished, STATUS_LABEL, type ProviderKind, type Settings } from "./api";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const settingsForm = $<HTMLFormElement>("settings");
const where = $<HTMLParagraphElement>("where");

let settings: Settings;

// --- permissions -------------------------------------------------------------
async function checkPermissions() {
  const p = await api.permissions();
  $("perms").hidden = p.accessibility && p.screen_recording;
  $<HTMLButtonElement>("perm-screen").disabled = p.screen_recording;
  $<HTMLButtonElement>("perm-ax").disabled = p.accessibility;
}
$("perm-screen").onclick = async () => {
  if (!(await api.requestScreenCapture())) await api.openPrivacy("screen_recording");
};
$("perm-ax").onclick = () => api.openPrivacy("accessibility");
$("perm-recheck").onclick = checkPermissions;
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
}

function readSettings(): Settings {
  const s = { ...settings };
  const str = (k: keyof Settings) => (field(k).value ?? "").trim();
  s.provider = str("provider") as ProviderKind;
  s.ollama_host = str("ollama_host");
  s.ollama_model = str("ollama_model");
  s.openrouter_model = str("openrouter_model");
  s.openrouter_eu = (field("openrouter_eu") as HTMLInputElement).checked;
  s.openai_base_url = str("openai_base_url");
  s.openai_model = str("openai_model");
  s.verify = Number(str("verify"));
  s.confirm = str("confirm") as Settings["confirm"];
  s.max_steps = Math.max(5, Math.min(100, Number(str("max_steps")) || 30));
  s.keep_run_logs = (field("keep_run_logs") as HTMLInputElement).checked;
  s.image_format = str("image_format") as Settings["image_format"];
  s.voice = str("voice") as Settings["voice"];
  s.voice_locale = str("voice_locale");
  s.hidden_apps = str("hidden_apps")
    .split(",")
    .map((a) => a.trim())
    .filter(Boolean);
  return s;
}

function showProviderFields() {
  const provider = field("provider").value;
  settingsForm.querySelectorAll<HTMLFieldSetElement>("fieldset[data-for]").forEach((fs) => {
    fs.hidden = !fs.dataset.for!.split(" ").includes(provider);
  });
  refreshKeyState();
}
field("provider").addEventListener("change", showProviderFields);

async function refreshKeyState() {
  const provider = field("provider").value as ProviderKind;
  if (provider === "ollama") return;
  const status = await api.keyStatus();
  const account = provider === "openrouter" ? "openrouter" : "openai-compat";
  $("key-state").textContent = status[account] ? "· saved in the Keychain" : "· not set";
}

async function showWhere(s: Settings) {
  const model =
    s.provider === "ollama" ? s.ollama_model : s.provider === "openrouter" ? s.openrouter_model : s.openai_model;
  where.textContent = `${model || "no model"} · screenshots go to ${await api.dataLocation(s)}`;
}

settingsForm.addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const state = $("settings-state");
  try {
    settings = readSettings();
    await api.saveSettings(settings);
    state.textContent = "Saved";
    showWhere(settings);
  } catch (e) {
    state.textContent = String(e);
  }
  setTimeout(() => (state.textContent = ""), 2500);
});

$("key-save").onclick = async () => {
  const input = $<HTMLInputElement>("api-key");
  try {
    await api.setApiKey(field("provider").value as ProviderKind, input.value);
    input.value = "";
  } catch (e) {
    $("key-state").textContent = `· ${e}`;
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
    meta.textContent = `${STATUS_LABEL[r.status] ?? r.status} · ${r.steps} steps · ${r.wall_s.toFixed(0)} s · ${r.started_at}`;
    li.title = r.message;
    li.append(task, meta);
    list.append(li);
  }
  if (!list.children.length) list.innerHTML = '<li class="muted">No runs yet.</li>';
}

async function init() {
  settings = await api.getSettings();
  fillSettings(settings);
  showWhere(settings);
  checkPermissions();
  loadHistory();
}
init();
