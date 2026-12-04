// Dedicated slim Vite build for the Helm mini-window (design/desktop-reference/tray/mini-ui.js + mini-ui.css).
// Bundles only @ui/kit primitives + mini-window views + the 14 DIY widgets, excluding the main app's
// session reader, Markdown renderer, Git graph, pricing editor, and project workbench.
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import path from "node:path";
import { createRequire } from "node:module";
import type { Plugin } from "vite";
import { scopeUtilities } from "./scripts/scope-utilities.mjs";

const require = createRequire(import.meta.url);
const vendor = path.resolve(__dirname, "src/vendor/fluid");

const scopeLayer = (): Plugin => ({
  name: "helm-mini-ui-scope-utilities",
  enforce: "post",
  generateBundle(_, bundle) {
    for (const file of Object.values(bundle)) {
      if (file.type === "asset" && file.fileName.endsWith(".css")) {
        file.source = scopeUtilities(String(file.source));
      }
    }
  },
});

export default defineConfig(({ mode }) => ({
  root: __dirname,
  plugins: [react(), tailwindcss(), scopeLayer()],
  resolve: {
    alias: [
      { find: /^@\/lib\/icons-tabler$/, replacement: path.resolve(__dirname, "src/mini-icons-tabler.tsx") },
      { find: /^@\/components\/ui\//, replacement: vendor + "/components/" },
      { find: /^@\/lib\//, replacement: vendor + "/lib/" },
      { find: /^@\/hooks\//, replacement: vendor + "/hooks/" },
      { find: /^@ui\//, replacement: path.resolve(__dirname, "src") + "/" },
    ],
  },
  define: {
    "process.env.NODE_ENV": JSON.stringify(mode === "development" ? "development" : "production"),
    __AGENT_UI_VERSION__: JSON.stringify(require("../package.json").version),
  },
  build: {
    outDir: process.env.MINI_UI_OUT || path.resolve(__dirname, "../design/desktop-reference/tray"),
    emptyOutDir: false,
    target: "chrome130",
    cssCodeSplit: false,
    sourcemap: false,
    reportCompressedSize: false,
    lib: {
      entry: path.resolve(__dirname, "src/mini-main.tsx"),
      formats: ["iife"],
      name: "HelmMiniUiBundle",
      fileName: () => "mini-ui.js",
      cssFileName: "mini-ui",
    },
    rollupOptions: { output: { inlineDynamicImports: true } },
  },
}));
