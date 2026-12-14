// Builds the React layer into design/desktop-reference/ui as route-split ESM (`agent-ui.js` +
// `chunks/*.js`) and one scoped stylesheet (`agent-ui.css`), loaded via `<script type="module">`
// under `script-src 'self'` (no eval, no remote network). Output is committed and checked by
// `tests/m1/ui-bundle.test.js`.
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import path from "node:path";
import { createRequire } from "node:module";
import type { Plugin } from "vite";
import { scopeUtilities } from "./scripts/scope-utilities.mjs";
import { licenseNotices } from "./scripts/license-notices.mjs";

const require = createRequire(import.meta.url);
const vendor = path.resolve(__dirname, "src/vendor/fluid");

// Utilities apply only inside React roots (ui/scripts/scope-utilities.mjs); license notices ship beside the bundle.
const scopeLayer = (): Plugin => ({
  name: "agent-ui-scope-utilities",
  enforce: "post",
  generateBundle(_, bundle) {
    for (const file of Object.values(bundle)) if (file.type === "asset" && file.fileName.endsWith(".css")) file.source = scopeUtilities(String(file.source));
    // Third-party notices for what the bundle contains (ui/scripts/license-notices.mjs).
    const ids = Object.values(bundle).flatMap(file => (file.type === "chunk" ? Object.keys(file.modules) : []));
    this.emitFile({ type: "asset", fileName: "agent-ui.LICENSES.txt", source: licenseNotices(ids, vendor, path.resolve(__dirname, "../node_modules")) });
  },
});

export default defineConfig(({ mode }) => ({
  base: "./",
  root: __dirname,
  plugins: [react(), tailwindcss(), scopeLayer()],
  // Vendored fluid-functionalism files keep their upstream "@/..." imports.
  resolve: {
    alias: [
      ...(process.env.AGENT_UI_INCLUDE_DEV === "1"
        ? []
        : [{ find: /^\.\/dev\/fixtures$/, replacement: path.resolve(__dirname, "src/dev/fixtures-tauri.ts") }]),
      { find: /^@\/lib\/icons-tabler$/, replacement: path.resolve(__dirname, "src/app-icons-tabler.tsx") },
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
    outDir: process.env.AGENT_UI_OUT || path.resolve(__dirname, "../design/desktop-reference/ui"),
    emptyOutDir: true,
    target: "chrome130",
    modulePreload: false,
    cssCodeSplit: false,
    sourcemap: false,
    reportCompressedSize: false,
    rollupOptions: {
      input: path.resolve(__dirname, "src/main.tsx"),
      output: {
        format: "es",
        entryFileNames: "agent-ui.js",
        chunkFileNames: "chunks/[name]-[hash:8].js",
        assetFileNames: asset => (asset.names?.some(n => n.endsWith(".css")) ? "agent-ui.css" : "assets/[name]-[hash:8][extname]"),
      },
    },
  },
}));
