import { copyFileSync, mkdirSync, readFileSync, statSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { defineConfig, type Plugin } from "vite";

const fromSite = (path: string) => fileURLToPath(new URL(path, import.meta.url));

const version = /^version = "(.+)"$/m.exec(readFileSync(fromSite("../Cargo.toml"), "utf8"))?.[1];
if (!version) throw new Error("No workspace version in Cargo.toml");

const engineBytes = (() => {
  try {
    return statSync(fromSite("public/engine.wasm")).size;
  } catch {
    throw new Error("public/engine.wasm is missing. Run `npm run engine` first.");
  }
})();

const repositoryAssets = (): Plugin => ({
  name: "repository-assets",
  buildStart() {
    mkdirSync(fromSite("public"), { recursive: true });
    copyFileSync(fromSite("../assets/icon/tsg.svg"), fromSite("public/tsg.svg"));
    copyFileSync(fromSite("../assets/icon/tsg-256.png"), fromSite("public/tsg-256.png"));
  },
  transformIndexHtml: (html) => html.replaceAll("%APP_VERSION%", version),
});

export default defineConfig({
  base: "./",
  plugins: [repositoryAssets()],
  define: { __ENGINE_BYTES__: JSON.stringify(engineBytes) },
  build: { rolldownOptions: { input: [fromSite("index.html"), fromSite("promo.html")] }, chunkSizeWarningLimit: 600 },
});
