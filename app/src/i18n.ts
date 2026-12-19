// myDive's own words in English and Italian. The language comes from lib.rs (ui_language): the
// one chosen in the settings, or the Mac's first preferred language. Pages mark their text with
// data-i18n (the text), data-i18n-placeholder, data-i18n-title and data-i18n-aria (aria-label);
// code calls t(). Messages that come from Rust, the agent or the voice helper are in English and
// are translated by matching them (said()): what the model writes is left as it is.
import { invoke } from "@tauri-apps/api/core";

export type Lang = "en" | "it";

const en = {
  // HUD: the orb
  "orb.ready": "Ready",
  "orb.listen": "Listening",
  "orb.think": "Thinking",
  "orb.act": "Working",
  "orb.ask": "Needs you",
  "orb.pause": "Paused",
  "orb.block": "Blocked",
  "orb.done": "Done",
  "orb.label": "myDive: {state}. {detail}",
  "orb.click": "myDive: click to type a task",
  "orb.clickTitle": "Click to type a task",
  "orb.stopHint": " · click to stop (⌘⇧⎋)",
  "orb.newHint": " · click for a new task",
  "idle.off": "click to type a task",
  "idle.hold": "click and say what to do, click again to run it (or hold right ⌥)",
  "idle.always": "say “myDive, …” and what to do; a click types it",
  "grip.label": "Move myDive",
  "grip.title": "Drag to move myDive",
  // HUD: typing
  "ask.task": "Task",
  "ask.placeholder": "What should I do?",
  "ask.settings": "Settings",
  "ask.hint": "↩ run · esc close",
  "ask.state": "type what to do, Enter runs it",
  // HUD: voice
  "say.close": "Click to close",
  "say.settings": "Open settings",
  "say.cancel": "✕ Cancel",
  "say.type": "Type instead",
  "voice.opening": "opening the microphone…",
  "voice.moment": "one moment…",
  "voice.listening": "Listening…",
  "voice.listeningState": "listening",
  "voice.again": "click the orb again to run it",
  "voice.countdown": "runs in {s} s · click or Esc to cancel",
  "voice.countdownState": "{text} (runs in {s} s, click or Esc to cancel)",
  "voice.status": "voice",
  "voice.run": "on it",
  // HUD: the run
  "run.look": "Let me look at the screen",
  "run.doneThink": "I think it's done",
  "run.checking": "checking",
  "run.verify": "Is it really done?",
  "run.verifyOf": "checking {round} of {of}",
  "run.blocked": "a safety rule stopped that action",
  "run.changed": "What changed?",
  "run.failed": "That didn't work",
  "run.retry": "trying another way",
  "run.stopping": "stopping after the current action",
  "confirm.text": "myDive wants to run",
  "confirm.allow": "Allow",
  "confirm.deny": "Deny",
  "confirm.state": "allow {what}?",
  "confirm.yes": "going on",
  "confirm.no": "not allowed",
  "resume.text": "You moved the mouse, so I paused. Shall I go on from here?",
  "resume.go": "Go on",
  "resume.stop": "Stop",
  "resume.state": "you have the mouse; go on or stop",
  // How a run ended
  "status.done": "Done",
  "status.max_steps": "Gave up (step limit)",
  "status.takeover": "Stopped: you moved the mouse",
  "status.denied": "Stopped: not allowed",
  "status.stopped": "Stopped",
  "status.refusal": "The model declined",
  "status.parse_error": "The model's reply was unreadable",
  "status.max_tokens": "The model's reply was cut off",
  "status.error": "Error",
  // Settings window
  "set.title": "myDive settings",
  "set.nav": "Settings",
  "set.general": "General",
  "set.model": "Model",
  "set.voice": "Voice",
  "set.privacy": "Privacy",
  "set.history": "History",
  "set.screen": "Screen Recording",
  "set.screenWhy": "to see the screen",
  "set.ax": "Accessibility",
  "set.axWhy": "to use the mouse and keyboard: pick “Ignore system protections”, not chosen apps",
  "set.open": "Open…",
  "set.allowed": "✓ Allowed",
  "set.notAllowed": "Not allowed",
  "set.using": "Using myDive",
  "set.usingText":
    "Click the orb and type a task, or talk to it (Voice). ⌘⇧⎋ stops a running task; moving the mouse pauses it.",
  "set.language": "Language",
  "set.languageWhy": "of myDive's windows and bubbles",
  "set.languageAuto": "Like the Mac",
  "set.running": "While a task runs",
  "set.askBefore": "Ask before",
  "set.askBeforeWhy": "risky: quitting an app, moving to the Trash",
  "set.risky": "Risky actions only",
  "set.all": "Every action",
  "set.verify": "Check the result before finishing",
  "set.verify0": "No",
  "set.verify1": "Once",
  "set.verify2": "Twice (recommended)",
  "set.steps": "Step limit",
  "set.stepsWhy": "a task stops after this many steps",
  "set.provider": "Provider",
  "set.ollama": "Ollama (local or Ollama cloud)",
  "set.openai": "OpenAI-compatible server",
  "set.ollamaHost": "Ollama address",
  "set.modelName": "Model",
  "set.eu": "EU only",
  "set.euWhy": "eu.openrouter.ai, Business and Enterprise plans",
  "set.serverUrl": "Server URL",
  "set.apiKey": "API key",
  "set.key": "Key",
  "set.keyPlaceholder": "stored in the macOS Keychain",
  "set.keyRemove": "Remove",
  "set.keySave": "Save key",
  "set.keySaved": "Saved in the Keychain",
  "set.keyNone": "Not set",
  "set.where": "{model}. Screenshots go to {where}.",
  "set.noModel": "No model set",
  "set.voiceMode": "Voice",
  "set.voiceOff": "Off: type in the orb",
  "set.voiceHold": "Click the orb or hold right ⌥",
  "set.voiceAlways": "Always listening for “myDive, …”",
  "set.voiceLang": "Spoken language",
  "set.voiceLangSystem": "The system's",
  "set.voiceFoot":
    "Heard on this Mac by macOS (version 26 or later); nothing is recorded. Click the orb, speak, click it again to run what it heard; ✕ Cancel drops it.",
  "set.format": "Screenshots sent to the model",
  "set.jpeg": "JPEG (a third of the upload)",
  "set.png": "PNG (sharpest)",
  "set.hidden": "Keep these apps out of the screenshots",
  "set.hiddenWhy": "myDive's own windows are always left out",
  "set.hiddenPlaceholder": "1Password, Messages",
  "set.logs": "Keep screenshots of each run",
  "set.logsWhy": "on this Mac, for debugging",
  "set.noRuns": "No runs yet.",
  "set.steps_n": "{n} steps",
  "set.profile": "Profile",
  "set.profileActive": "Active profile",
  "set.profileActiveWhy": "its instructions go with every task",
  "set.profileNone": "None",
  "set.profileName": "Name",
  "set.profileText": "Instructions",
  "set.profileTextWhy": "How you work, which apps and folders you use, how your company does things. Written like a note to a new colleague.",
  "set.profilePlaceholder": "Save documents in ~/Documents/Work. Tickets go in the Notes app: title TICKET: and the customer's name, the problem on the next line.",
  "set.profileCount": "{n} / {max} characters",
  "set.profileDelete": "Delete",
  "set.profileDeleteAsk": "Confirm delete",
  "set.profileDeleteWhy": "Click again to delete {name} for good. Export it first to keep a copy.",
  "set.profileDeleted": "Deleted {name}",
  "set.profileExport": "Export…",
  "set.profileExported": "Saved as {path}",
  "set.profileNew": "New profile",
  "set.profileNewName": "New profile",
  "set.profileImport": "Import…",
  "set.profileImported": "Imported {name}, now active",
  "set.profileFoot": "A profile is a text file: export it to carry it to another Mac or to hand it to colleagues. It holds no keys or passwords. It is advice, not a lock: the model follows a profile, it is not bound by it.",
  "set.saved": "Saved",
  "set.notSaved": "Not saved: {e}",
};

export type Key = keyof typeof en;

const it: Record<Key, string> = {
  "orb.ready": "Pronto",
  "orb.listen": "In ascolto",
  "orb.think": "Sto pensando",
  "orb.act": "Al lavoro",
  "orb.ask": "Serve il tuo ok",
  "orb.pause": "In pausa",
  "orb.block": "Bloccato",
  "orb.done": "Fatto",
  "orb.label": "myDive: {state}. {detail}",
  "orb.click": "myDive: clicca per scrivere un'attività",
  "orb.clickTitle": "Clicca per scrivere un'attività",
  "orb.stopHint": " · clicca per fermare (⌘⇧⎋)",
  "orb.newHint": " · clicca per una nuova attività",
  "idle.off": "clicca per scrivere cosa fare",
  "idle.hold": "clicca e di' cosa fare, clicca di nuovo per eseguire (o tieni premuto ⌥ destro)",
  "idle.always": "di' “myDive, …” e cosa fare; un clic per scriverlo",
  "grip.label": "Sposta myDive",
  "grip.title": "Trascina per spostare myDive",
  "ask.task": "Attività",
  "ask.placeholder": "Cosa devo fare?",
  "ask.settings": "Impostazioni",
  "ask.hint": "↩ esegui · esc chiudi",
  "ask.state": "scrivi cosa fare, Invio per eseguire",
  "say.close": "Clicca per chiudere",
  "say.settings": "Apri le impostazioni",
  "say.cancel": "✕ Annulla",
  "say.type": "Scrivilo invece",
  "voice.opening": "apro il microfono…",
  "voice.moment": "un attimo…",
  "voice.listening": "Ti ascolto…",
  "voice.listeningState": "in ascolto",
  "voice.again": "clicca di nuovo l'orb per eseguire",
  "voice.countdown": "parte tra {s} s · clic o Esc per annullare",
  "voice.countdownState": "{text} (parte tra {s} s, clic o Esc per annullare)",
  "voice.status": "voce",
  "voice.run": "ci penso io",
  "run.look": "Guardo lo schermo",
  "run.doneThink": "Credo di aver finito",
  "run.checking": "controllo",
  "run.verify": "È fatto davvero?",
  "run.verifyOf": "controllo {round} di {of}",
  "run.blocked": "una regola di sicurezza ha fermato l'azione",
  "run.changed": "Cosa è cambiato?",
  "run.failed": "Non ha funzionato",
  "run.retry": "provo in un altro modo",
  "run.stopping": "mi fermo dopo l'azione in corso",
  "confirm.text": "myDive vuole eseguire",
  "confirm.allow": "Consenti",
  "confirm.deny": "Nega",
  "confirm.state": "consentire {what}?",
  "confirm.yes": "vado avanti",
  "confirm.no": "non consentito",
  "resume.text": "Hai mosso il mouse e mi sono fermato. Continuo da qui?",
  "resume.go": "Continua",
  "resume.stop": "Ferma",
  "resume.state": "il mouse è tuo; continua o ferma",
  "status.done": "Fatto",
  "status.max_steps": "Mi sono arreso (limite di passi)",
  "status.takeover": "Fermato: hai mosso il mouse",
  "status.denied": "Fermato: non consentito",
  "status.stopped": "Fermato",
  "status.refusal": "Il modello si è rifiutato",
  "status.parse_error": "Non si capisce la risposta del modello",
  "status.max_tokens": "La risposta del modello è stata troncata",
  "status.error": "Errore",
  "set.title": "Impostazioni di myDive",
  "set.nav": "Impostazioni",
  "set.general": "Generali",
  "set.model": "Modello",
  "set.voice": "Voce",
  "set.privacy": "Privacy",
  "set.history": "Cronologia",
  "set.screen": "Registrazione schermo",
  "set.screenWhy": "per vedere lo schermo",
  "set.ax": "Accessibilità",
  "set.axWhy": "per usare mouse e tastiera: scegli “Ignora protezioni di sistema”, non le singole app",
  "set.open": "Apri…",
  "set.allowed": "✓ Consentito",
  "set.notAllowed": "Non consentito",
  "set.using": "Come si usa",
  "set.usingText":
    "Clicca l'orb e scrivi cosa fare, oppure parlagli (Voce). ⌘⇧⎋ ferma un'attività in corso; se muovi il mouse si mette in pausa.",
  "set.language": "Lingua",
  "set.languageWhy": "delle finestre e dei fumetti di myDive",
  "set.languageAuto": "Come il Mac",
  "set.running": "Durante un'attività",
  "set.askBefore": "Chiedi prima di",
  "set.askBeforeWhy": "azioni rischiose: chiudere un'app, spostare nel Cestino",
  "set.risky": "Solo azioni rischiose",
  "set.all": "Ogni azione",
  "set.verify": "Controlla il risultato prima di finire",
  "set.verify0": "No",
  "set.verify1": "Una volta",
  "set.verify2": "Due volte (consigliato)",
  "set.steps": "Limite di passi",
  "set.stepsWhy": "dopo questi passi un'attività si ferma",
  "set.provider": "Fornitore",
  "set.ollama": "Ollama (locale o Ollama cloud)",
  "set.openai": "Server compatibile con OpenAI",
  "set.ollamaHost": "Indirizzo di Ollama",
  "set.modelName": "Modello",
  "set.eu": "Solo UE",
  "set.euWhy": "eu.openrouter.ai, piani Business ed Enterprise",
  "set.serverUrl": "URL del server",
  "set.apiKey": "Chiave API",
  "set.key": "Chiave",
  "set.keyPlaceholder": "salvata nel Portachiavi di macOS",
  "set.keyRemove": "Rimuovi",
  "set.keySave": "Salva la chiave",
  "set.keySaved": "Salvata nel Portachiavi",
  "set.keyNone": "Non impostata",
  "set.where": "{model}. Gli screenshot vanno a: {where}.",
  "set.noModel": "Nessun modello",
  "set.voiceMode": "Voce",
  "set.voiceOff": "Spenta: scrivi nell'orb",
  "set.voiceHold": "Clic sull'orb o ⌥ destro tenuto premuto",
  "set.voiceAlways": "Sempre in ascolto di “myDive, …”",
  "set.voiceLang": "Lingua parlata",
  "set.voiceLangSystem": "Quella del sistema",
  "set.voiceFoot":
    "Il riconoscimento avviene su questo Mac, con macOS 26 o successivo; non viene registrato niente. Clicca l'orb, parla, cliccalo di nuovo per eseguire quello che ha sentito; ✕ Annulla lo scarta.",
  "set.format": "Screenshot inviati al modello",
  "set.jpeg": "JPEG (un terzo dei dati)",
  "set.png": "PNG (più nitido)",
  "set.hidden": "Escludi queste app dagli screenshot",
  "set.hiddenWhy": "le finestre di myDive sono sempre escluse",
  "set.hiddenPlaceholder": "1Password, Messaggi",
  "set.logs": "Conserva gli screenshot di ogni esecuzione",
  "set.logsWhy": "su questo Mac, per il debug",
  "set.noRuns": "Ancora nessuna esecuzione.",
  "set.steps_n": "{n} passi",
  "set.profile": "Profilo",
  "set.profileActive": "Profilo attivo",
  "set.profileActiveWhy": "le sue istruzioni accompagnano ogni compito",
  "set.profileNone": "Nessuno",
  "set.profileName": "Nome",
  "set.profileText": "Istruzioni",
  "set.profileTextWhy": "Come lavori, quali app e cartelle usi, come si fanno le cose in azienda. Scritte come un appunto per un nuovo collega.",
  "set.profilePlaceholder": "Salva i documenti in ~/Documenti/Lavoro. I ticket vanno nell'app Note: titolo TICKET: e il nome del cliente, il problema nella riga sotto.",
  "set.profileCount": "{n} / {max} caratteri",
  "set.profileDelete": "Elimina",
  "set.profileDeleteAsk": "Conferma eliminazione",
  "set.profileDeleteWhy": "Clicca di nuovo per eliminare {name} per sempre. Esportalo prima se vuoi tenerne una copia.",
  "set.profileDeleted": "{name} eliminato",
  "set.profileExport": "Esporta…",
  "set.profileExported": "Salvato in {path}",
  "set.profileNew": "Nuovo profilo",
  "set.profileNewName": "Nuovo profilo",
  "set.profileImport": "Importa…",
  "set.profileImported": "{name} importato e attivo",
  "set.profileFoot": "Un profilo è un file di testo: esportalo per portarlo su un altro Mac o darlo ai colleghi. Non contiene chiavi né password. È un consiglio, non un lucchetto: il modello segue un profilo, non ne è vincolato.",
  "set.saved": "Salvato",
  "set.notSaved": "Non salvato: {e}",
};

const words: Record<Lang, Record<Key, string>> = { en, it };
export let lang: Lang = "en";

export function t(key: Key, vars: Record<string, string | number> = {}): string {
  return words[lang][key].replace(/\{(\w+)\}/g, (_, v) => String(vars[v] ?? ""));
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

/** Asks lib.rs which language to speak, and translates the page. */
export async function loadLanguage(): Promise<Lang> {
  try {
    lang = (await invoke<string>("ui_language")) === "it" ? "it" : "en";
  } catch {
    lang = navigator.language.startsWith("it") ? "it" : "en";
  }
  applyI18n();
  return lang;
}

// English messages from Rust, the agent and the voice helper, matched whole, with what they carry
// ($1, $2) kept. A message that matches none stays as it is.
const SAID: [RegExp, string][] = [
  [/^choose a model in Settings$/, "scegli un modello nelle Impostazioni"],
  [/^add your OpenRouter API key in Settings$/, "aggiungi la chiave API di OpenRouter nelle Impostazioni"],
  [/^type a task first$/, "prima scrivi cosa fare"],
  [
    /^the instructions are (\d+) characters long, at most (\d+).*$/,
    "le istruzioni sono lunghe $1 caratteri, al massimo $2: ogni passo di ogni compito le manda al modello",
  ],
  [/^the file holds no instructions$/, "il file non contiene istruzioni"],
  [/^a task is already running$/, "c'è già un'attività in corso"],
  [/^the key is empty$/, "la chiave è vuota"],
  [
    /^another myDive run is using the desktop \(the app, the CLI or the MCP server\)$/,
    "un'altra esecuzione di myDive sta usando la scrivania (l'app, la riga di comando o il server MCP)",
  ],
  [/^cannot check for other myDive runs: (.*)$/s, "non riesco a controllare le altre esecuzioni di myDive: $1"],
  [/^stopped by the user$/, "fermato da te"],
  [/^mouse moved by the user.*$/s, "hai mosso il mouse"],
  [/^the user did not allow: (.*)$/s, "non hai consentito: $1"],
  [/^kill switch: stopping$/, "interruttore d'emergenza: mi fermo"],
  [/^voice needs macOS (\d+) or later$/, "la voce richiede macOS $1 o successivo"],
  [/^the voice helper \(mydive-listen\) is missing from the app$/, "nell'app manca l'aiutante della voce (mydive-listen)"],
  [/^could not listen: (.*)$/s, "non riesco ad ascoltare: $1"],
  [/^held for a minute: what was heard is dropped$/, "tenuto premuto per un minuto: quello che ho sentito è scartato"],
  [/^the voice helper did not finish: what was heard is dropped$/, "l'ascolto non è finito: quello che ho sentito è scartato"],
  [/^the voice helper stopped before listening$/, "l'ascolto si è fermato prima di cominciare"],
  [
    /^the microphone did not open: is myDive allowed in System Settings, Privacy & Security, Microphone\?$/,
    "il microfono non si è aperto: myDive è consentito in Impostazioni di Sistema, Privacy e sicurezza, Microfono?",
  ],
  [
    /^no sound came from the microphone: check the input in System Settings, Sound$/,
    "dal microfono non arriva nessun suono: controlla l'ingresso in Impostazioni di Sistema, Suono",
  ],
  [/^Speech recognition does not support (.*) on this Mac\.$/, "Su questo Mac il riconoscimento vocale non supporta $1."],
  [/^Downloading the speech model for (.*), once…$/, "Scarico il modello vocale per $1, solo la prima volta…"],
  [/^The speech model for (.*?) could not be downloaded: (.*)$/s, "Non riesco a scaricare il modello vocale per $1: $2"],
  [/^Allow myDive to use the microphone$/, "Consenti a myDive di usare il microfono"],
  [
    /^myDive may not use the microphone: allow it in System Settings > Privacy & Security > Microphone\.$/,
    "myDive non può usare il microfono: consentilo in Impostazioni di Sistema > Privacy e sicurezza > Microfono.",
  ],
  [/^no microphone$/, "nessun microfono"],
  [/^The microphone did not start: (.*)$/s, "Il microfono non è partito: $1"],
  [/^Speech recognition did not start: (.*)$/s, "Il riconoscimento vocale non è partito: $1"],
  [/^Ollama cloud \(ollama\.com servers\): screenshots leave this computer$/, "Ollama cloud (i server di ollama.com): gli screenshot escono da questo computer"],
  [/^this computer \(local model\): screenshots never leave it$/, "questo computer (modello locale): gli screenshot non escono mai"],
  [/^the Ollama server at (.*)$/, "il server Ollama su $1"],
  [
    /^OpenRouter EU endpoint: processed and routed only within the EU\/EEA, UK and Switzerland$/,
    "OpenRouter UE: elaborati e instradati solo in UE/SEE, Regno Unito e Svizzera",
  ],
  [
    /^OpenRouter: the model's provider, wherever OpenRouter routes it \(not limited to the EU\)$/,
    "OpenRouter: il fornitore del modello, ovunque OpenRouter lo instradi (non solo in UE)",
  ],
  [/^the server at (.*)$/, "il server su $1"],
];

/** A message from Rust, the agent or the voice helper, in the current language when it is known. */
export function said(message: string): string {
  if (lang === "en") return message;
  for (const [re, to] of SAID) if (re.test(message)) return message.replace(re, to);
  return message;
}

/** A run's start time (UTC from SQLite) as local time in the current language. */
export function when(utc: string): string {
  const d = new Date(/[zZ+]/.test(utc) ? utc : `${utc.replace(" ", "T")}Z`);
  return Number.isNaN(d.getTime())
    ? utc
    : d.toLocaleString(lang === "it" ? "it-IT" : "en-GB", { dateStyle: "medium", timeStyle: "short" });
}
