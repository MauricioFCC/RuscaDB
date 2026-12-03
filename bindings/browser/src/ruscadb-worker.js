// Worker del navegador: instancia el reactor WASI de RuscaDB y atiende RPC.
import {
  WASI,
  File,
  OpenFile,
  ConsoleStdout,
  PreopenDirectory,
} from "../vendor/browser_wasi_shim/index.js";
import { loadFiles, saveFiles } from "./idb.js";

const DB_PATH = "/tmp/ruscadb.data";
let exports = null;
let files = null;
let ready = null;

function encoder() {
  return new TextEncoder();
}

function decoder() {
  return new TextDecoder();
}

/** Llama a la ABI C del reactor y devuelve el JSON de respuesta. */
function call(command) {
  const input = encoder().encode(JSON.stringify(command));
  const pointer = exports.rdb_alloc(input.length);
  new Uint8Array(exports.memory.buffer, pointer, input.length).set(input);
  const length = exports.rdb_call(pointer, input.length);
  exports.rdb_free(pointer, input.length);
  const resultPointer = exports.rdb_result_ptr();
  const resultLength = Number(exports.rdb_result_len());
  const bytes = new Uint8Array(exports.memory.buffer, resultPointer, resultLength);
  return JSON.parse(decoder().decode(bytes));
}

/** Carga el wasm y arranca el reactor (sin `_start`, vía `initialize`). */
async function start(wasmUrl) {
  if (ready) return ready;
  ready = (async () => {
    const restored = await loadFiles();
    files = new Map();
    for (const [name, data] of restored) {
      files.set(name, new File(data));
    }
    const fds = [
      new OpenFile(new File([])),
      ConsoleStdout.lineBuffered((line) => console.log(`[ruscadb] ${line}`)),
      ConsoleStdout.lineBuffered((line) => console.warn(`[ruscadb] ${line}`)),
      new PreopenDirectory("/tmp", files),
    ];
    const wasi = new WASI(["ruscadb"], [], fds);
    const response = await fetch(wasmUrl);
    if (!response.ok) {
      throw new Error(`no se pudo cargar ${wasmUrl}: ${response.status}`);
    }
    const bytes = await response.arrayBuffer();
    const { instance } = await WebAssembly.instantiate(bytes, {
      wasi_snapshot_preview1: wasi.wasiImport,
    });
    wasi.initialize(instance);
    exports = instance.exports;
    const opened = call({
      op: "open",
      path: DB_PATH,
      pool: 64,
      max_prepared: 8,
    });
    if (!opened.ok) throw new Error(opened.error?.message ?? "open falló");
  })();
  return ready;
}

self.onmessage = async (event) => {
  const { id, wasmUrl, command } = event.data;
  try {
    if (command.op === "init") {
      await start(wasmUrl);
      self.postMessage({ id, result: { ok: true } });
      return;
    }
    await start(wasmUrl);
    const result = call(command);
    await saveFiles(files);
    self.postMessage({ id, result });
  } catch (error) {
    await saveFiles(files ?? new Map()).catch(() => {});
    self.postMessage({
      id,
      result: {
        ok: false,
        error: { code: "worker", message: String(error), where: "browser-worker" },
      },
    });
  }
};
