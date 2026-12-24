// Profile: the user's own instructions, sent with every task.
import { api, INSTRUCTIONS_MAX } from "../api";
import { said, t } from "../i18n";
import { profileDeleted, saveProfileChoice, settings } from "./form";
import { $ } from "./page";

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

export async function loadProfiles(select: string | null = settings?.profile ?? null) {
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
      profileNote(t("set.notSaved", { e: said(e) }), true);
    }
  });
}

$("profile-active").addEventListener("change", async () => {
  const file = $<HTMLSelectElement>("profile-active").value || null;
  await saveProfileChoice(file);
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
  await saveProfileChoice(file);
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
  profileDeleted();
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
    profileNote(said(e), true);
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
    await saveProfileChoice(file);
    await loadProfiles(file);
    profileNote(t("set.profileImported", { name: $<HTMLInputElement>("profile-name").value }));
  } catch (e) {
    profileNote(said(e), true);
  }
});
