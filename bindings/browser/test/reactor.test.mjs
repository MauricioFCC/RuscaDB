// Smoke real del reactor WASI de RuscaDB con el shim de navegador.
// Ejecuta el mismo `.wasm` que usa el Worker y valida prepared + persistencia.
import "fake-indexeddb/auto";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import {
  WASI,
  File,
  OpenFile,
  ConsoleStdout,
  PreopenDirectory,
} from "../vendor/browser_wasi_shim/index.js";
import { clearFiles, loadFiles, saveFiles } from "../src/idb.js";

const wasmUrl =
  process.env.RUSCADB_WASM ??
  new URL(
    "../../../target/wasm-wasip1/wasm32-wasip1/debug/ruscadb_wasm_wasi.wasm",
    import.meta.url,
  );
const wasmPath = wasmUrl instanceof URL ? fileURLToPath(wasmUrl) : wasmUrl;
const wasmBytes = await readFile(wasmPath);

async function boot(files) {
  const fds = [
    new OpenFile(new File([])),
    ConsoleStdout.lineBuffered((line) => console.log(`[wasi] ${line}`)),
    ConsoleStdout.lineBuffered((line) => console.error(`[wasi] ${line}`)),
    new PreopenDirectory("/tmp", files),
  ];
  const wasi = new WASI(["ruscadb"], [], fds);
  const { instance } = await WebAssembly.instantiate(wasmBytes, {
    wasi_snapshot_preview1: wasi.wasiImport,
  });
  wasi.initialize(instance);
  const exports = instance.exports;
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  return (command) => {
    const input = encoder.encode(JSON.stringify(command));
    const pointer = exports.rdb_alloc(input.length);
    new Uint8Array(exports.memory.buffer, pointer, input.length).set(input);
    const length = exports.rdb_call(pointer, input.length);
    exports.rdb_free(pointer, input.length);
    const output = new Uint8Array(
      exports.memory.buffer,
      exports.rdb_result_ptr(),
      Number(exports.rdb_result_len()),
    );
    return JSON.parse(decoder.decode(output.slice(0, length)));
  };
}

await clearFiles();
const files = new Map();
const call = await boot(files);
assertOk(call({ op: "open", path: "/tmp/ruscadb.data", pool: 64, max_prepared: 4 }));
assertOk(
  call({
    op: "create_table",
    name: "t",
    columns: [
      { name: "id", type: "int" },
      { name: "name", type: "text" },
    ],
  }),
);

const insert = call({ op: "prepare", sql: "INSERT INTO t (id, name) VALUES ($1, $2)" });
assertOk(insert);
assertOk(
  call({
    op: "execute",
    statement: insert.id,
    params: [
      { type: "int", value: 7 },
      { type: "text", value: "browser" },
    ],
  }),
);

const select = call({ op: "prepare", sql: "SELECT * FROM t WHERE id = $1" });
assertOk(select);
const selected = call({
  op: "execute",
  statement: select.id,
  params: [{ type: "int", value: 7 }],
});
assertOk(selected);
if (selected.row_count !== 1 || selected.rows[0]?.name !== "browser") {
  throw new Error(`fila inesperada: ${JSON.stringify(selected)}`);
}
console.log("BROWSER_SHIM_PREPARED_ROWS=1");

await saveFiles(files);
const restored = await loadFiles();
if (!restored.has("ruscadb.data") || !restored.has("ruscadb.manifest.json")) {
  throw new Error(`persistencia incompleta: ${[...restored.keys()].join(", ")}`);
}
console.log("BROWSER_IDB_FILES=" + restored.size);

// "Recarga": un módulo WASM nuevo con el VFS restaurado debe ver la fila.
const reloadedFiles = new Map(
  [...restored].map(([name, data]) => [name, new File(data)]),
);
const callReloaded = await boot(reloadedFiles);
assertOk(callReloaded({ op: "open", path: "/tmp/ruscadb.data", pool: 64, max_prepared: 4 }));
const select2 = callReloaded({
  op: "prepare",
  sql: "SELECT * FROM t WHERE id = $1",
});
assertOk(select2);
const reloaded = callReloaded({
  op: "execute",
  statement: select2.id,
  params: [{ type: "int", value: 7 }],
});
assertOk(reloaded);
if (reloaded.row_count !== 1) {
  throw new Error(`recarga sin fila: ${JSON.stringify(reloaded)}`);
}
console.log("BROWSER_IDB_RELOAD_ROWS=1");

function assertOk(result) {
  if (!result.ok) {
    throw new Error(`WASI error: ${JSON.stringify(result)}`);
  }
}
