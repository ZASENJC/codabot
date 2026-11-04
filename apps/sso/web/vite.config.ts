import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";

export default defineConfig({
  base: "/sso/",
  plugins: [vue()],
  server: {
    proxy: {
      "/api/sso": { target: `http://127.0.0.1:${process.env.CODA_SSO_PORT || 3010}`, changeOrigin: false },
      "/oidc": { target: `http://127.0.0.1:${process.env.CODA_SSO_PORT || 3010}`, changeOrigin: false },
    },
  },
  build: {
    outDir: "../../../build/cloudSsoWeb",
    emptyOutDir: true,
  },
});
