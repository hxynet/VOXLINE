import { defineConfig } from "vite";

export default defineConfig({
  clearScreen: false,
  resolve: {
    // Older builds left emitted .js beside the TypeScript sources.
    extensions: [".mjs", ".mts", ".ts", ".tsx", ".js", ".jsx", ".json"],
  },
  server: {
    port: 5173,
    strictPort: true,
  },
  build: {
    target: "es2022",
  },
});
