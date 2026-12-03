# RuscaDB en navegador (WASI + IndexedDB)

Motor relacional completo de RuscaDB dentro de un `.wasm`, sin servidor:

- `ruscadb-wasm-wasi` compila un **reactor WASI** (`cdylib`) con ABI C
  (`rdb_alloc`/`rdb_call`/`rdb_free`).
- `vendor/browser_wasi_shim` (MIT/Apache, c?digo vendorizado) implementa `wasi_snapshot_preview1` en JS; el demo no necesita bundler.
- El VFS es un `PreopenDirectory("/tmp")` en memoria; cada operación se
  persiste en **IndexedDB** (`ruscadb.data`, `.wal`, `.manifest.json`, etc.).
- `RuscaDB` ejecuta el reactor en un **Web Worker** y expone
  `createTable`, `prepare`, `execute`, `closeStatement` y `close`.

## Build

```bash
rustup target add wasm32-wasip1
cargo build -p ruscadb-wasm-wasi --target wasm32-wasip1
```

Salida:

```text
target/wasm32-wasip1/debug/ruscadb_wasm_wasi.wasm
```

En este repo el target dir puede estar aislado; el demo usa
`target/wasm-wasip1/wasm32-wasip1/debug/ruscadb_wasm_wasi.wasm`.

## Demo

```bash
python -m http.server 8000
# abrir http://localhost:8000/bindings/browser/demo.html
```

El botón **Abrir** crea/restaura la base desde IndexedDB; **Crear tabla +
insertar** usa un `INSERT` preparado; **SELECT preparado** consulta por `$1`.

## Tests

```bash
cd bindings/browser
npm install   # solo fake-indexeddb para los tests
npm test
```

Los tests ejecutan el reactor con el shim en Node:

- `test/reactor.test.mjs`: prepared roundtrip + recarga desde IndexedDB.
- `test/idb.test.mjs`: roundtrip del VFS IndexedDB.
