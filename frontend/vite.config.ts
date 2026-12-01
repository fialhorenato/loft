import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const backendPort = process.env.LOFT_PORT ?? "7420";
const backend = process.env.LOFT_BACKEND ?? `http://127.0.0.1:${backendPort}`;

export default defineConfig({
  plugins: [react(), tailwindcss()],
  // Loft builds its web app on the machine that serves it, so the page knows whether it runs on a Mac before
  // /api/info answers: Mac-only features neither flash in off the Mac nor pop in late on it.
  define: { __LOFT_BUILT_ON_MAC__: JSON.stringify(process.platform === "darwin") },
  server: {
    port: Number(process.env.LOFT_WEB_PORT ?? 7421),
    strictPort: true,
    // The Help menu's Glossary imports the repo's GLOSSARY.md: only that file outside the frontend is served.
    fs: { allow: [".", "../GLOSSARY.md"] },
    proxy: {
      // changeOrigin sends the backend its own Host, so the Host check passes here; Vite's own allowedHosts
      // check on the dev server is what stops DNS rebinding in dev.
      "/api": { target: backend, changeOrigin: true },
    },
  },
});
