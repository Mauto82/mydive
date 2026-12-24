// Model, first half: who uses the Mac (a model or Claude), what of it is installed, and the
// programs allowed in.
import { api, type ClaudeFound } from "../api";
import { said, t } from "../i18n";
import { field, save, settings } from "./form";
import { $, whenKeychainAnswers } from "./page";

export function showDriverParts() {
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

/** The Claude Code folders on screen with another myDive: Use this app cleans up only those. */
let shownFolders: string[] = [];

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
export async function loadDrivers() {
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
}

function textRow(text: string): HTMLElement {
  const row = document.createElement("div");
  row.className = "row text";
  const label = document.createElement("span");
  label.className = "label";
  label.textContent = text;
  row.append(label);
  return row;
}

/** The programs the user allowed in the orb, each with a button that takes it off. */
async function loadClients() {
  const box = $("clients");
  const list = await whenKeychainAnswers(api.listClients(), () => {
    box.replaceChildren(textRow(t("set.keychainWait")));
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
    box.append(textRow(t("set.clientsNone")));
  }
}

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
    note.textContent = said(e);
    note.classList.add("error");
  }
  loadDrivers();
}
$("connect-code").onclick = () => connect("code");
$("connect-app").onclick = () => connect("app");
