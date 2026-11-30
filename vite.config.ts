import { defineConfig } from "vite";

export default defineConfig({
  clearScreen: false,
  server: {
    port: 1422,
    strictPort: true,
    host: "127.0.0.1",
  },
});
