import { defineConfig } from "vite";

// Tauri expects a fixed dev port (see tauri.conf.json devUrl).
export default defineConfig({
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: false
  },
  build: {
    target: "chrome110",
    // matches tauri.conf.json frontendDist: "../dist" (relative to src-tauri)
    outDir: "dist",
    emptyOutDir: true,
    sourcemap: false,
    assetsInlineLimit: 8192
  },
  envPrefix: ["VITE_", "TAURI_"]
});
