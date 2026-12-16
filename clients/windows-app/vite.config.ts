import { resolve } from "node:path";
import { defineConfig } from "vite";

// Three pages: the main window, the floating bar and the approval dialog.
// Everything is bundled locally; nothing is loaded from the network.
export default defineConfig({
  clearScreen: false,
  build: {
    target: "es2022",
    outDir: "dist",
    emptyOutDir: true,
    modulePreload: { polyfill: false },
    rollupOptions: {
      input: {
        index: resolve(import.meta.dirname, "index.html"),
        bar: resolve(import.meta.dirname, "bar.html"),
        approval: resolve(import.meta.dirname, "approval.html"),
      },
    },
  },
});
