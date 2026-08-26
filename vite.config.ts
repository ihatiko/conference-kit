import { resolve } from "path";
import { defineConfig } from "vite";

// @ts-expect-error process is a nodejs global
const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(async () => ({

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  build: {
    rollupOptions: {
      input: {
        audience: resolve(__dirname, "audience.html"),
        speaker: resolve(__dirname, "speaker.html"),
      },
    },
  },
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: ["vitest.setup.ts"],
    environmentOptions: {
      jsdom: {
        url: "http://localhost",
      },
    },
    // e2e/ holds WebdriverIO specs (run via `npx wdio run e2e/wdio.conf.js`),
    // not vitest — they use `describe`/`it` globals from a different runner.
    exclude: ["**/node_modules/**", "e2e/**"],
  },
}));
