// Test unitario de la persistencia IndexedDB del VFS (sin navegador).
import "fake-indexeddb/auto";
import { File } from "../vendor/browser_wasi_shim/index.js";
import { clearFiles, loadFiles, saveFiles } from "../src/idb.js";

const files = new Map([
  ["ruscadb.data", new File(new TextEncoder().encode("datos"))],
  ["ruscadb.wal", new File(new Uint8Array([1, 2, 3]))],
]);

await clearFiles();
await saveFiles(files);
const restored = await loadFiles();
if (restored.size !== 2) throw new Error(`esperaba 2 ficheros, hay ${restored.size}`);
const data = new TextDecoder().decode(restored.get("ruscadb.data"));
if (data !== "datos") throw new Error(`roundtrip inválido: ${data}`);
const wal = restored.get("ruscadb.wal");
if (!(wal instanceof Uint8Array) || wal[0] !== 1 || wal[2] !== 3) {
  throw new Error("WAL no restaurado");
}
await clearFiles();
if ((await loadFiles()).size !== 0) throw new Error("clear no vació la base");
console.log("BROWSER_IDB_ROUNDTRIP_OK");
