import { resolve } from "node:path";
import { defineConfig } from "vite";

// Two windows: the main window (task, settings, history) and the HUD shown while a task runs.
export default defineConfig({
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: {
    target: "safari16",
    rollupOptions: {
      input: { main: resolve(__dirname, "index.html"), hud: resolve(__dirname, "hud.html"),
        guide: resolve(__dirname, "guide.html"),
      },
    },
  },
});
