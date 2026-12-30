import { defineConfig } from "vitest/config";
import app from "../vite.config.ts";

export default defineConfig({
  resolve: app.resolve,
  test: {
    include: ["e2e/**/*.e2e.ts"],
    setupFiles: ["fake-indexeddb/auto", "src/rules/testing.ts"],
    testTimeout: 20_000,
    // Those that run at the same time mostly wait for the server, so none of them has to wait for another one.
    maxConcurrency: 10,
  },
});
