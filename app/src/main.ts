// The settings window: which pane shows, the language, and what is read when it opens. Each pane is
// a file in settings/; form.ts holds the settings and saves them.
import "./dev-mock";
import { loadLanguage } from "./i18n";
import { loadDrivers, showDriverParts } from "./settings/drivers";
import { loaded, openForm, settings } from "./settings/form";
import { checkPermissions, permissionMissing } from "./settings/general";
import { loadHistory } from "./settings/history";
import { $ } from "./settings/page";
import { loadProfiles } from "./settings/profile";
import { refreshKeyState, showProviderFields, showWhere } from "./settings/provider";
import { chosenMic, gainValue, loadMics } from "./settings/voice";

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

/** The language changed: the marked text was redone by loadLanguage, the rest is redone here. */
async function relanguage() {
  await loadLanguage();
  showPane(location.hash.slice(1));
  checkPermissions();
  refreshKeyState();
}

async function init() {
  await loadLanguage();
  await openForm({ mic: chosenMic, languageChanged: relanguage, saved: showWhere });
  showProviderFields();
  showDriverParts();
  gainValue();
  loadMics();
  showWhere(settings);
  loadDrivers();
  await checkPermissions();
  // A missing permission opens on General, where it is.
  showPane(permissionMissing() ? "general" : location.hash.slice(1));
}
init();
