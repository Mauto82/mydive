// myDive's own words in the user's language: one file per language in locales/. The language comes
// from language.rs (ui_language): the one chosen in the settings, or the Mac's first preferred language.
// Pages mark their text with data-i18n (the text), data-i18n-placeholder, data-i18n-title and
// data-i18n-aria (aria-label); code calls t(). What Rust and the voice helper tell the user comes as
// a notice, a code with its values, and said() finds the words under "notice.<code>"; its English is
// in Rust, so en.json has none. notices.rs tests that no file misses a word or a notice.
import { invoke } from "@tauri-apps/api/core";
import en from "./locales/en.json";
import it from "./locales/it.json";
import winEn from "./locales/windows/en.json";
import winIt from "./locales/windows/it.json";

export type Lang = "en" | "it";
export type Key = keyof typeof en;

/** Windows's web view says so. The page looks and speaks a little differently there: locales/windows
 * has the words that name the Mac, its keys or its Keychain. */
const onWindows = navigator.userAgent.includes("Windows");
document.documentElement.classList.toggle("windows", onWindows);

const words: Record<Lang, Record<Key, string>> = onWindows
  ? { en: { ...en, ...winEn }, it: { ...it, ...winIt } }
  : { en, it };
export let lang: Lang = "en";

type Values = Record<string, string | number>;
const fill = (text: string, values: Values) => text.replace(/\{(\w+)\}/g, (_, v) => String(values[v] ?? ""));

export function t(key: Key, values: Values = {}): string {
  return fill(words[lang][key], values);
}

/** What Rust tells the user (crates/core/src/notice.rs). No code: words that are not myDive's (the
 * model's, macOS's, a vendor's error), shown as they are. `text` is the English. */
export interface Notice {
  code: string | null;
  args: Record<string, string>;
  text: string;
}

/** What a failed command threw: a notice, or Tauri's own words. */
export function asNotice(e: unknown): Notice {
  if (typeof e === "object" && e !== null && "text" in e) return e as Notice;
  return { code: null, args: {}, text: String(e) };
}

/** A notice, or what a failed command threw, in the current language. */
export function said(e: unknown): string {
  const n = asNotice(e);
  const own = (words[lang] as Record<string, string>)[`notice.${n.code}`];
  return own === undefined ? n.text : fill(own, n.args);
}

/** The label of how a run ended (status from RunStatus). */
export function statusLabel(status: string): string {
  const key = `status.${status}` as Key;
  return key in en ? t(key) : status;
}

/** Puts the page's marked text in the current language. */
export function applyI18n(root: ParentNode = document) {
  document.documentElement.lang = lang;
  for (const el of root.querySelectorAll<HTMLElement>("[data-i18n]")) el.textContent = t(el.dataset.i18n as Key);
  for (const el of root.querySelectorAll<HTMLInputElement>("[data-i18n-placeholder]"))
    el.placeholder = t(el.dataset.i18nPlaceholder as Key);
  for (const el of root.querySelectorAll<HTMLElement>("[data-i18n-title]")) el.title = t(el.dataset.i18nTitle as Key);
  for (const el of root.querySelectorAll<HTMLElement>("[data-i18n-aria]"))
    el.setAttribute("aria-label", t(el.dataset.i18nAria as Key));
}

/** Asks language.rs which language to speak, and translates the page. */
export async function loadLanguage(): Promise<Lang> {
  try {
    lang = (await invoke<string>("ui_language")) === "it" ? "it" : "en";
  } catch {
    lang = navigator.language.startsWith("it") ? "it" : "en";
  }
  applyI18n();
  return lang;
}

/** A run's start time (UTC from SQLite) as local time in the current language. */
export function when(utc: string): string {
  const d = new Date(/[zZ+]/.test(utc) ? utc : `${utc.replace(" ", "T")}Z`);
  return Number.isNaN(d.getTime())
    ? utc
    : d.toLocaleString(lang === "it" ? "it-IT" : "en-GB", { dateStyle: "medium", timeStyle: "short" });
}
