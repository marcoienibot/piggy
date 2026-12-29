import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join, sep } from "node:path";
import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import type { Plugin } from "vite";
import { configDefaults, defineConfig } from "vitest/config";

/** Tells the service worker which files make up this build. */
function precache(): Plugin {
  return {
    name: "piggy-precache",
    apply: "build",
    writeBundle({ dir = "dist" }) {
      const files = readdirSync(dir, { encoding: "utf8", recursive: true })
        .filter((file) => file !== "sw.js" && statSync(join(dir, file)).isFile())
        .sort();
      const version = createHash("sha256");
      for (const file of files) {
        version.update(file).update(readFileSync(join(dir, file)));
      }
      const paths = files.map((file) =>
        file === "index.html" ? "/" : `/${file.replaceAll(sep, "/")}`,
      );
      const worker = join(dir, "sw.js");
      const code = readFileSync(worker, "utf8")
        .replace("__PRECACHE__", JSON.stringify(paths))
        .replace("__VERSION__", JSON.stringify(version.digest("hex").slice(0, 16)));
      writeFileSync(worker, code);
    },
  };
}

/** Built from crates/rules with wasm-pack. See the README. */
const rules = fileURLToPath(new URL("../crates/rules/pkg/", import.meta.url));

export default defineConfig({
  plugins: [react(), precache()],
  resolve: { alias: { "piggy-rules": join(rules, "piggy_rules.js") } },
  build: {
    // The server's Content-Security-Policy does not allow data: URLs.
    assetsInlineLimit: 0,
    rolldownOptions: {
      input: ["index.html", "sw/sw.ts"],
      output: {
        entryFileNames: ({ name }) => (name === "sw" ? "sw.js" : "assets/[name]-[hash].js"),
      },
    },
  },
  server: {
    port: 5173,
    strictPort: true,
    proxy: { "/api": "http://127.0.0.1:4747", "/mcp": "http://127.0.0.1:4747" },
    fs: { allow: [".", rules] },
  },
  test: {
    environment: "jsdom",
    exclude: [...configDefaults.exclude, "e2e"],
    setupFiles: ["fake-indexeddb/auto", "src/rules/testing.ts"],
  },
});
