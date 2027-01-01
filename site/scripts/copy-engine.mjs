import { copyFile, mkdir } from "node:fs/promises";

const source = new URL("../engine/target/wasm32-unknown-unknown/release/site_engine.wasm", import.meta.url);
const destination = new URL("../public/engine.wasm", import.meta.url);

await mkdir(new URL("../public/", import.meta.url), { recursive: true });
await copyFile(source, destination);
