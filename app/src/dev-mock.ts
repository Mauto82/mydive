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
    provider: "ollama",
    ollama_host: "http://127.0.0.1:11434",
    ollama_model: "glm-5.4:cloud",
    openrouter_model: "z-ai/glm-5.4",
    openrouter_eu: false,
    openai_base_url: "http://127.0.0.1:1234/v1",
    openai_model: "",
    verify: 2,
    max_steps: 30,
    confirm: "risky",
    keep_run_logs: false,
    max_edge: 1280,
    image_format: "jpeg",
    hidden_apps: [],
    voice: "hold",
    voice_locale: "",
    language: "auto",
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
    data_location: "Ollama cloud (ollama.com servers): screenshots leave this computer",
    key_status: {},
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
      return answers[cmd] ?? null;
    },
  };
  (window as unknown as Record<string, unknown>).mydiveEmit = (event: string, payload: unknown) => {
    for (const id of listeners.get(event) ?? []) callbacks.get(id)?.({ event, payload, id });
  };
}

export {};
