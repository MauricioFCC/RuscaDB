// Ejecuta el ejemplo WASI de RuscaDB con Node (sin wasmtime/wasm-pack).
// Uso: node scripts/wasi_smoke.mjs <ruta.wasm>
import { WASI } from "node:wasi";
import { readFile } from "node:fs/promises";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const wasmPath = process.argv[2];
if (!wasmPath) {
  console.error("uso: node scripts/wasi_smoke.mjs <ruta.wasm>");
  process.exit(2);
}

const dir = mkdtempSync(join(tmpdir(), "ruscadb-wasi-"));
const wasi = new WASI({
  version: "preview1",
  args: ["wasi_smoke", "/tmp/ruscadb-wasi.data"],
  env: {},
  preopens: { "/tmp": dir },
});
const module = await WebAssembly.compile(await readFile(wasmPath));
const instance = await WebAssembly.instantiate(module, wasi.getImportObject());
const code = wasi.start(instance);
if (code !== 0) {
  console.error(`WASI exit=${code}`);
  process.exit(code ?? 1);
}
