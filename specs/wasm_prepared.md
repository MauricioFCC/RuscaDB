---
id: SPEC-0215
feature: wasm_prepared
status: implemented
maturity: real
owner: bindings-team
appetite_days: 12
boundaries:
  crates: [ruscadb-wasm, ruscadb-wasm-wasi, ruscadb, ruscadb-query]
  files:
    - crates/ruscadb-wasm/src/lib.rs
    - crates/ruscadb-wasm/Cargo.toml
    - crates/ruscadb-wasm/src/session.rs
    - crates/ruscadb-wasm-wasi/src/lib.rs
    - crates/ruscadb-wasm-wasi/Cargo.toml
    - bindings/browser/src/ruscadb.js
    - bindings/browser/src/ruscadb-worker.js
    - bindings/browser/src/idb.js
    - crates/ruscadb/src/prepared_api.rs
  out_of_scope:
    - persistencia de sesiones entre pestañas o workers
    - red, servidor o protocolo pgwire
    - paridad de todas las features nativas (backup, KMS, WAL cifrado)
fr:
  - { id: FR-0215-01, desc: "wasm_session_new(config) crea una sesión con Database en memoria/IndexedDB y devuelve un id opaco" }
  - { id: FR-0215-02, desc: "wasm_prepare(session, sql) valida y devuelve {id, param_count, columns} sin ejecutar" }
  - { id: FR-0215-03, desc: "wasm_execute(session, id, params_json) ejecuta SELECT/DML con params tipados y devuelve filas/affected_rows" }
  - { id: FR-0215-04, desc: "wasm_prepare_free y wasm_session_close liberan handles sin fugas; ids no se reutilizan" }
  - { id: FR-0215-05, desc: "wasm_capabilities reporta soporte de prepared, VFS y límites de memoria" }
nf:
  - { id: NF-0215-01, desc: "sin panics en la frontera; errores JSON {code,message,where} tipados" }
  - { id: NF-0215-02, desc: "cache LRU acotada por max_prepared y memoria O(sesiones + statements)" }
  - { id: NF-0215-03, desc: "params nunca se interpolan en SQL; límite de longitud de SQL y de filas" }
  - { id: NF-0215-04, desc: "una sesión no se comparte entre workers; handles opacos e impredecibles" }
acceptance_criteria:
  - id: AC-0215-01
    given: un módulo WASM con una tabla y una sentencia preparada
    when: se ejecuta con params tipados
    then: devuelve las mismas filas que el motor nativo para el mismo dataset
    test: test_ac_0215_01_wasm_prepared_roundtrip
  - id: AC-0215-02
    given: un id desconocido, un statement cerrado o params con aridad/tipo incorrecto
    when: se ejecuta
    then: devuelve error JSON tipado sin panic y sin mutar la sesión
    test: test_ac_0215_02_wasm_prepared_errors
  - id: AC-0215-03
    given: max_prepared=2 y tres prepares
    when: se prepara el tercero
    then: se desaloja el LRU, el handle desalojado falla cerrado y la memoria no crece sin cota
    test: test_ac_0215_03_wasm_prepared_lru
  - id: AC-0215-04
    given: un dataset de conformance con SELECT/DML/joins/subconsultas
    when: se ejecuta en WASM y en nativo
    then: filas canónicas y errores coinciden (mismo hash de resultados)
    test: test_ac_0215_04_wasm_conformance
exit_criteria:
  - cargo test -p ruscadb-wasm --all-features
  - wasm-pack test --headless --chrome crates/ruscadb-wasm
  - cargo xtask trace / contract / audit verdes
  - benchmark de tamaño del binario WASM documentado (< 8 MB gzip objetivo)
rollback:
  - feature `wasm-session` off; se conservan parser/HNSW/FTS stateless y el ABI actual
sandbox:
  - wasm-pack test --headless --chrome crates/ruscadb-wasm
---
# SPEC-0215 — Prepared statements en WASM

## Contexto

`ruscadb-wasm` es stateless: expone `parse_query_json`, búsqueda vectorial,
BM25 y AEAD, pero **no tiene `Database`, catálogo, heap ni handles**. Un
prepared real necesita estado de sesión y un executor dentro del módulo WASM.
Esta spec define el contrato completo y el plan de implementación; **no se
implementa en este corte** porque el coste (VFS + motor + binario) no es KISS.

Fuentes: PGlite (Postgres completo en WASM con VFS `memory://`/`idb://` y
protocolo extendido con parámetros), PGlite API (`query(sql, params)` usa
extended query protocol) y Arrow Flight SQL (handles opacos para prepared).
Ver `docs/research/frontier-2026-12-02-heavy-gaps.md` (H1/H2).

## Superficie

Nuevo módulo `crates/ruscadb-wasm/src/session.rs` detrás de la feature
`wasm-session`, más el wrapper JS y los tipos TypeScript. No toca el ABI C ni
los bindings Python/Node.

API propuesta (JSON, sin `unsafe`):

```text
wasm_session_new({vfs:"memory"|"idb"|"file", name?, max_memory_bytes?, max_prepared?})
  -> {ok:true, session:"s_<opaque>"} | {ok:false, error:{code,message,where}}

wasm_prepare(session, sql)
  -> {ok:true, id:"p_<opaque>", param_count:N, columns:[...]}
   | {ok:false, error:{...}}

wasm_execute(session, id, params_json)
  -> {ok:true, rows:[...], affected_rows:N}
   | {ok:false, error:{...}}

wasm_prepare_free(session, id) -> {ok:true}
wasm_session_close(session)   -> {ok:true}
wasm_capabilities()           -> {ok:true, prepared:true, vfs:[...], limits:{...}}
```

Errores: `unknown_session`, `unknown_statement`, `param_arity`,
`param_type`, `sql_too_long`, `memory_limit`, `vfs_error`, `unsupported`.

## Notas de diseño

### Opciones evaluadas

| Opción | Descripción | Veredicto |
|---|---|---|
| A. Motor completo en WASM con VFS | Portar `Database` a `wasm32`, VFS memoria/IndexedDB, sesión + LRU | **Recomendada a futuro**; 12+ días |
| B. Prepared stateless sobre parser | Guardar AST en JS y ejecutar funciones puras | **Descartada**: no hay executor relacional |
| C. RPC a un host nativo | Delegar a un servidor | **Descartada**: rompe offline/embebido |

### Sesión y handles

```text
Session {
  db: Database,                 // VFS memory/idb
  prepared: LruMap<Handle, Prepared>,
  next_id: u64,                 // nunca reutiliza ids
  max_prepared: usize,
  max_memory_bytes: Option<u64>,
}
```

- Handle = `session_id` + `statement_id` con generación; un id viejo falla
  cerrado tras desalojo/close.
- Una sesión pertenece a un worker JS; no se comparte entre hilos.
- `prepare` valida sintaxis, aridad y tipos; `execute` solo hace bind + plan.
- El cache es LRU acotado; el desalojo no invalida la sesión.

### VFS y persistencia

- `memory://`: efímero, ideal para tests y notebooks.
- `idb://`: persistencia best-effort en IndexedDB; requiere adapter async y
  manejo de cuotas.
- `file://`: solo Node/Deno con VFS síncrono; no en navegador.
- La durabilidad se declara explícitamente: sin fsync real en navegador.

### Seguridad

- Parámetros siempre por binding; cero interpolación de strings.
- Límite de longitud de SQL, de statements y de filas devueltas.
- Handles opacos y no adivinables; un handle de otra sesión falla cerrado.
- Sin red, sin eval, sin `unsafe`.

## Complejidad

```text
session_new: O(1) + O(VFS)
prepare:     O(|SQL|) una vez
execute:     O(bind + plan) + O(filas)
memoria:     O(sesiones) + O(LRU) + O(resultado del lote)
```

## Fases

1. **F1**: sesión en memoria + prepare/execute/free + errores + LRU.
2. **F2**: VFS `idb://` con cuotas y recuperación; conformance nativo vs WASM.
3. **F3**: optimización de tamaño (wasm-opt, features), worker y multi-pestaña.

## Riesgos

- Tamaño del binario y tiempo de compilación WASM.
- Ausencia de fsync/threads reales en el navegador; documentar semántica.
- Estado por worker; no compartir handles entre hilos JS.
- Divergencia de features nativas (backup, KMS, WAL cifrado) — fuera de alcance.

## Criterios de salida

- Conformance de filas/errores contra el motor nativo (hash canónico).
- LRU y límites verificados con tests; cero panics en frontera.
- `wasm-pack test` verde y tamaño de binario medido.

## Plan de pruebas

| Nivel | Prueba | Gate |
|---|---|---|
| Unitario host | sesión, LRU, handles, errores, params | `cargo test -p ruscadb-wasm` |
| Aceptación | AC-0215-01..04 | `cargo xtask trace` |
| WASM real | `wasm-pack test --headless --chrome` | CI wasm |
| Conformance | mismo dataset nativo vs WASM, hash canónico | job `conformance` |
| Adversarial | handles inválidos, SQL enorme, params profundos | sin panic/OOM |

## Observabilidad y compatibilidad

- Contadores: `wasm_sessions`, `wasm_prepared`, `wasm_prepare_hits/misses`,
  `wasm_evictions`, `wasm_execute_rows`, `wasm_errors{code}`.
- Logs sin SQL con datos sensibles ni params.
- La feature es aditiva: no cambia el ABI C ni el formato persistido; los
  bindings actuales siguen funcionando sin `wasm-session`.

## Estado y desbloqueo

- **Estado**: `proposed/stub`; no hay código de producción ni tests activos.
- **Bloqueo**: VFS abstracto + `Database` sin `std::fs` + executor en WASM.
- **Para pasar a `accepted`**: F1 (sesión en memoria + LRU) con conformance y
  presupuesto de binario aprobado.
