import vue from "@vitejs/plugin-vue";
import { defineConfig } from "vite";

export default defineConfig({
  base: "./",
  resolve: { dedupe: ["rust-canvas-engine"] },
  plugins: [vue()],
  build: { rollupOptions: { output: { inlineDynamicImports: true } } },
});
