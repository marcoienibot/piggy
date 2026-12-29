import { defineConfig } from "vitest/config";

export default defineConfig({
  test: { include: ["e2e/**/*.e2e.ts"], setupFiles: ["fake-indexeddb/auto"], testTimeout: 20_000 },
});
