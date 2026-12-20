import { defineConfig } from "vitest/config";

export default defineConfig({
  define: { __KPZ_TARGET__: JSON.stringify("chrome") },
  test: {
    environment: "jsdom",
    include: ["tests/**/*.test.{ts,mjs}"],
    setupFiles: ["tests/setup.ts"],
  },
});
