// Model, second half: the provider with its fields and its key, and where the screenshots go
// (shown in Privacy too).
import { api, type ProviderKind, type Settings } from "../api";
import { said, t } from "../i18n";
import { field } from "./form";
import { $, whenKeychainAnswers } from "./page";

export function showProviderFields() {
  const provider = field("provider").value;
  document.querySelectorAll<HTMLFieldSetElement>("fieldset[data-for]").forEach((fs) => {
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

export async function refreshKeyState() {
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

export async function showWhere(s: Settings) {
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

$("key-save").onclick = async () => {
  const input = $<HTMLInputElement>("api-key");
  try {
    await api.setApiKey(field("provider").value as ProviderKind, input.value);
    input.value = "";
  } catch (e) {
    $("key-state").textContent = said(e);
    return;
  }
  refreshKeyState();
};
$("key-delete").onclick = async () => {
  await api.deleteApiKey(field("provider").value as ProviderKind);
  refreshKeyState();
};
