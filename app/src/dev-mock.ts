/// <reference types="vite/client" />
// In a plain browser (vite dev, no Tauri) the pages still open: commands get stand-in answers and
// window.mydiveEmit(event, payload) plays an event, to look at every state of the orb and the
// settings without the app. ?lang=it or ?lang=en picks the language. Never in a build.
type Handler = (e: { event: string; payload: unknown; id: number }) => void;

if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
  const callbacks = new Map<number, Handler>();
  const listeners = new Map<string, number[]>();
  let next = 1;
  const lang = new URLSearchParams(location.search).get("lang") ?? "it";
  const settings = {
    driver: "auto",
    provider: "ollama",
    ollama_host: "http://127.0.0.1:11434",
    ollama_model: "glm-5.4:cloud",
    openrouter_model: "z-ai/glm-5.4",
    openrouter_eu: false,
    openai_base_url: "http://127.0.0.1:1234/v1",
    openai_model: "",
    anthropic_model: "claude-opus-5-5",
    google_model: "gemini-helium",
    verify: 2,
    max_steps: 30,
    more_steps: 10,
    at_limit: "user",
    alone_minutes: 60,
    confirm: "risky",
    keep_run_logs: false,
    max_edge: 1280,
    image_format: "jpeg",
    displays: "all",
    hidden_apps: [],
    voice: "hold",
    read_aloud: "never",
    voice_locale: "",
    mic: "",
    mic_gain: 100,
    wake_word: "my_dive",
    language: "auto",
    text_size: "normal",
    profile: "call-center.md" as string | null,
  };
  // Profiles kept in memory, like the files in the app's profiles folder.
  const profiles = new Map<string, { name: string; instructions: string }>([
    ["call-center.md", { name: "Call center", instructions: "Le chiamate arrivano su Telefono. I ticket vanno in Note: titolo TICKET: e il nome del cliente." }],
    ["casa.md", { name: "Casa", instructions: "Salva i documenti in ~/Documenti." }],
  ]);
  const freeFile = (name: string) => {
    const stem = name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "profile";
    let file = `${stem}.md`;
    for (let n = 2; profiles.has(file); n++) file = `${stem}-${n}.md`;
    return file;
  };
  const profileCommands: Record<string, (a: Record<string, unknown>) => unknown> = {
    list_mics: () => [
      { uid: "airpods", name: "AirPods", default: true },
      { uid: "BuiltInMicrophoneDevice", name: "MacBook Pro Microphone", default: false },
    ],
    mic_test_start: () => undefined,
    mic_test_stop: () => undefined,
    list_profiles: () => [...profiles].map(([file, p]) => ({ file, name: p.name })),
    read_profile: (a) => profiles.get(String(a.file)),
    save_profile: (a) => {
      const p = a.profile as { name: string; instructions: string };
      const n = [...p.instructions].length;
      if (n > 4000) throw { code: "profile_too_long", args: { n: String(n), max: "4000" }, text: `the instructions are ${n} characters long, at most 4000` };
      const file = (a.file as string | null) ?? freeFile(p.name);
      profiles.set(file, p);
      return file;
    },
    delete_profile: (a) => profiles.delete(String(a.file)),
    import_profile: (a) => {
      const file = freeFile(String(a.name).replace(/\.(md|txt)$/, ""));
      profiles.set(file, { name: String(a.name), instructions: String(a.text) });
      return file;
    },
    export_profile: (a) => `/Users/you/Downloads/mydive-${String(a.file)}`,
    save_settings: (a) => Object.assign(settings, a.settings),
  };
  const answers: Record<string, unknown> = {
    ui_language: lang,
    get_settings: settings,
    hud_side: { left: true, up: true },
    permissions: { screen_recording: true, accessibility: false },
    recent_runs: [
      { id: 2, started_at: "2026-12-19 10:22:33", task: "Apri la calcolatrice e calcola 12 per 7", provider: "ollama", status: "done", message: "84", steps: 4, wall_s: 9.2 },
      { id: 1, started_at: "2026-12-19 09:02:10", task: "Avvia Logic Pro", provider: "ollama", status: "takeover", message: "mouse moved by the user", steps: 2, wall_s: 16 },
    ],
    data_location: { code: "at_ollama_cloud", args: {}, text: "Ollama cloud (ollama.com servers): screenshots leave this computer" },
    key_status: {},
    list_clients: [["Terminal", "/System/Applications/Utilities/Terminal.app"]],
    detect_drivers: {
      ollama: { installed: true, running: true },
      claude_code: {
        installed: true,
        link: "this_app",
        other: null,
        folders: [
          { path: "/Users/me/Developer/mydive", command: "/Users/me/Developer/mydive/target/release/mydive mcp", shared: false },
          { path: "/Users/me/Developer/demo", command: "tart exec -i mydive-claude sh -c 'exec ~/bin/mydive mcp'", shared: true },
        ],
        connected: false,
      },
      claude_app: { installed: false, link: "none", other: null, folders: [], connected: false },
    },
  };
  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: "dev" }, currentWebview: { windowLabel: "dev", label: "dev" } },
    transformCallback(cb: Handler) {
      const id = next++;
      callbacks.set(id, cb);
      return id;
    },
    async invoke(cmd: string, args: Record<string, unknown> = {}) {
      if (cmd === "plugin:event|listen") {
        const ev = String(args.event);
        listeners.set(ev, [...(listeners.get(ev) ?? []), Number(args.handler)]);
        return Number(args.handler);
      }
      if (cmd === "plugin:event|unlisten") return null;
      if (profileCommands[cmd]) return profileCommands[cmd](args);
      return answers[cmd] ?? null;
    },
  };
  // A preview, never the app: say so on the page, or its stand-in answers (Accessibility not
  // allowed, buttons that do nothing) pass for the real settings (2026-12-20).
  if (location.pathname !== "/hud.html") {
    document.title = `[preview] ${document.title}`;
    const note = document.createElement("div");
    note.textContent =
      lang === "it"
        ? "Anteprima di sviluppo: dati finti, i pulsanti non fanno niente. Le impostazioni vere sono nell'app myDive."
        : "Development preview: made-up data, buttons do nothing. The real settings are in the myDive app.";
    note.style.cssText =
      "position:fixed;left:0;right:0;bottom:0;z-index:99;padding:6px 12px;font:12px system-ui;" +
      "background:#f5a623;color:#1d1d1f;text-align:center;pointer-events:none";
    document.addEventListener("DOMContentLoaded", () => document.body.append(note));
    if (document.body) document.body.append(note);
  }
  (window as unknown as Record<string, unknown>).mydiveEmit = (event: string, payload: unknown) => {
    for (const id of listeners.get(event) ?? []) callbacks.get(id)?.({ event, payload, id });
  };
}

export {};
