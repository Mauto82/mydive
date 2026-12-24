// General: the two permissions of macOS, read again each time the window comes to the front.
import { api } from "../api";
import { t } from "../i18n";
import { $ } from "./page";

function permRow(id: string, granted: boolean) {
  const state = $(`${id}-state`);
  state.textContent = granted ? t("set.allowed") : t("set.notAllowed");
  state.className = `state ${granted ? "ok" : "no"}`;
  $(id).hidden = granted;
}
export async function checkPermissions() {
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

export const permissionMissing = () => !$("perm-badge").hidden;
