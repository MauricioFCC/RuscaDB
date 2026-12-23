# Changelog

Todos los cambios notables de RuscaDB se documentan en este archivo.

El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y el
proyecto se adhiere a [Semantic Versioning](https://semver.org/lang/es/).

## [Unreleased]

### Changed

- **SPEC-0264 (2026-12-03)**: `FuzzyScorer` reutiliza
  `FuzzyMatcher::levenshtein` (se elimina la copia privada de la distancia) y
  normaliza la similitud por **caracteres** en vez de bytes UTF-8. En texto no
  ASCII la similitud deja de quedar inflada (`café` vs `cafe` pasa de 0.80 a
  0.75) y queda siempre en `[0, 1]`. Tests `test_ac_0264_*`; research en
  `docs/research/frontier-2026-12-03-fts-scoring-dedupe.md`.

### Fixed

- **SPEC-0261 (2026-12-23)**: matriz de compilacion de features de `ruscadb`.
  - `cargo check -p ruscadb --no-default-features` y la matriz de 77 features
    individuales compilan sin errores ni warnings.
  - Implicaciones corregidas en `Cargo.toml` (`geo` -> `rtree-split`,
    `sync` -> `crdt-sync`, `branching` -> `cow-btree`, `ivf-clustering` ->
    `ivf-pq`, `otel-real` -> `otel`, `prepared` -> `prepared-real`).
  - `FEATURES` completa las 6 features publicas ausentes (`arrow-flight`,
    `metrics-http`, `metrics-http-tls`, `otel-http`, `pgwire-tcp`,
    `pgwire-tls`) y `test_ac_0187_03_features_manifest` valida ambas
    direcciones.
  - Fallbacks exactos sin feature para KNN cuantizado (`quantized_exact`),
    KNN filtrado (FVS), GC MVCC (`deleted_tx < watermark`) y
    `page_fingerprint` (`crc32c`); API `persistent-hnsw`/`prepared`/vistas/
    query cache gateada correctamente.
  - `tests/feature_matrix.rs` con 3 ACs; research en
    `docs/research/frontier-2026-12-23-feature-matrix-fallbacks.md`.

### Added

- **SPEC-0263 (2026-12-23)**: seguimiento del guardian `xtask`.
  - `cargo xtask check-duplication [--update]`: bloques duplicados de >=12
    lineas normalizadas por par de ficheros; baseline `duplication-baseline.txt`
    (0 pares: la pasada de burn-down extrajo helpers en `eval.rs`, unifico
    `topk`-`join` y factorizo wrappers FFI) solo baja e ignora
    tests/strings/comments.
  - `check-complexity` distingue `||` de OR logico frente a closure vacia;
    baseline rebajado de 157 a **128** funciones (19 entradas: 7 por el
    heuristico, 3 por `check_specs`/`check_architecture`/`check_size` y 9 por
    `bench`/`guards`/`how`/`red`/`main`/`api_manifest` + 4 en `ruscadb`
    (`is_simple_select`, `extract_points`, `execute_insert`,
    `parse_window_spec`)).
  - `api-baseline.json` (1941 lineas, 45 KB) y
    `cargo xtask api-manifest --check api-baseline.json` cableado en el job
    `architecture`, release gate, `AGENTS.md`, `verification.md` y
    `release-checklist.md`.
  - Evidencia de suite completa y `cargo mutants` acotado a `xtask` en
    `docs/verification.md`; spec `specs/xtask_guardian_followups.md` (3 ACs).
- **SPEC-0262 (2026-12-23)**: `xtask` como guardian de calidad y trinquete.
  - `cargo xtask check-complexity [--update]`: mide lineas y complejidad
    ciclomatica simple por funcion de produccion, umbrales `[complexity]` de
    `architecture.toml` (60/10) y `complexity-baseline.txt` (solo baja; 157
    funciones congeladas, 0 nuevas).
  - `cargo xtask check-hygiene`: prohibe `unwrap`/`expect`/`panic!`/`todo!`/
    `unimplemented!`/`dbg!` en produccion (ignora `#[cfg(test)]` y ficheros de
    test); se corrige el unico hit real en `ruscadb-ffi`.
  - `cargo xtask check-features`: valida `FEATURES` (77) contra `[features]`,
    sin duplicados y con `default`/implicaciones existentes.
  - Lints de workspace a `deny` (`missing_docs`, `unwrap_used`, `expect_used`)
    y cableado en `ci.yml` (job `architecture`), `release.yml`, `AGENTS.md`,
    `docs/verification.md` y `docs/release-checklist.md`.
  - `crates/xtask/src/source.rs` (saneado de comentarios/strings/`cfg(test)`),
    `crates/xtask/tests/guardians.rs` y ACs `test_ac_0262_01..05`. Research:
    `docs/research/frontier-2026-12-23-xtask-quality-ratchets.md`.
- **SPEC-0253..0260 (2026-12-22)**: 8 specs nuevas implementadas y trazadas
  (23 ACs, 258 specs / 878 ACs):
  - SPEC-0253 `columnar_export`: `Database::export_arrow_ipc` (stream Arrow IPC
    determinista por lotes de 1024, NULL y tipos preservados).
  - SPEC-0254 `columnar_projection`: `ArrowColumnarTable::project`/`filter` no
    destructivos con `ColumnNotFound` tipado y soporte `Boolean`.
  - SPEC-0255 `mcp_write_guard`: RBAC centralizado en write tools MCP, rechazo
    estable `-32000` sin filtrar detalles y `read_only` en `tools/list`.
  - SPEC-0256 `otel_traces`: `SpanCollector` acotado opt-in, spans de
    `open/insert/query/update/delete/close`, export OTLP/JSON y `SloGate` p99/error rate.
  - SPEC-0257 `public_api_manifest`: `cargo xtask api-manifest [--json] [--check]`
    determinista con features, simbolos ordenados y gate de compatibilidad.
  - SPEC-0258 `rbac_audit_chain`: audit JSONL con `prev_hash`/`hash` SHA-256 y
    `verify_audit_chain`, denegaciones RBAC auditadas e instancias aisladas.
  - SPEC-0259 `store_sync`: `export_sync_delta`/`apply_sync_delta` LWW
    `(counter, actor)` con reloj vectorial monotono, tombstones e idempotencia.
  - SPEC-0260 `ts_materialized`: agregados OHLCV persistidos en sidecar
    versionado `<data>.ts_ohlcv.json`, retencion/downsampling opt-in y reopen.
- **Auditoría de paridad (2026-12-16)**: 24 specs `proposed` (SPEC-0229 ..
  SPEC-0252, 84 ACs planificados) que cubren los huecos reales de la auditoría
  M1–M22 deduplicados contra lo ya implementado; análisis en
  `docs/research/frontier-2026-12-16-audit-paridad.md`. `xtask trace`/`audit`
  exigen tests existentes solo a specs `implemented` (las `proposed` declaran
  tests planificados y no rompen T1); test de regresión en
  `crates/xtask/src/trace.rs`.
- **SPEC-0228 (2026-12-15)**: `Database::checkpoint()` público en modo claro:
  sincroniza `.data`, persiste el manifiesto (`epoch`/`checkpoint_lsn`) y
  compacta el `.wal` a un único marcador `Checkpoint` con LSN monotónico y
  orden crash-safe (invalida el primer frame antes de truncar). Rechaza con
  error tipado transacción activa (`ActiveTransaction`), cifrado
  (`Unsupported`) y solo lectura (`ReadOnly`). Renumerada de SPEC-0224 por
  colisión con `pgwire_auth_tls`. Tests `test_ac_0228_*` en
  `crates/ruscadb/tests/wal.rs` y unitarios en `ruscadb-wal/src/compact.rs`.
- **SPEC-0227 (2026-12-09)**: `cargo xtask how [crate]` genera el mapa de
  arquitectura para agentes desde `architecture.toml` (crates y aristas), las
  specs de frontera, `size-baseline.txt` y `unsafe-allowlist.toml`. Salida
  determinista y de solo lectura (resumen, depende de, consumido por, specs,
  donde vive, gotchas); crate desconocida sale con codigo 2. Extraccion previa
  de `graph.rs` y `trace.rs` para no crecer los ficheros congelados. Tests
  `test_ac_0227_*`; research en
  `docs/research/frontier-2026-12-09-poteto-methods.md`.

- **SPEC-0214 (2026-12-02)**: `cargo xtask check-size` congela el tamaño de los
  `.rs` de `crates/*/src` sobre el umbral de `architecture.toml` (800 líneas).
  `size-baseline.txt` versiona `ruta|lineas` (21 ficheros) y `--update` solo
  rebaja: un fichero nuevo sobre el umbral falla como "sin presupuesto" en vez
  de auto-inscribirse. Entra en T1/CI junto a `check-architecture`; tests
  `test_ac_0214_*` en `crates/xtask`.

### Added

- **Integración Swarmind (2026-11-06)**: `docs/RECOMENDACIONES-SWARMIND.md`
  documenta el contrato C-ABI consumido, benchmarks de KNN exacto/binario/
  cuantizado/filtrado y recomendaciones upstream (prepared en FFI, tipo de id
  para `search_filtered`, versión/capabilities, blobs y MCP).

### Added

- **Ciclo 14 (2026-11-04)**: `scripts/install.py`, instalador del ejecutable
  equivalente a `install.ps1`/`install.sh` ejecutable con
  `python scripts/install.py` (sin depender de la ExecutionPolicy de
  PowerShell). Detecta target, resuelve versión, verifica SHA-256 del binario,
  extrae con protección anti path-traversal, instala atómico y soporta
  `--dry-run`, `--version`, `--install-dir`, `--repo` (y sus env vars).
- `docs/instalacion.md`: sección Windows/Linux/macOS con el instalador Python.

### Fixed

- **Guardrail COST-001 (presupuesto)**: el agente avisaba "No se definio
  presupuesto de costo/tokens" en cada turno. Ahora resuelve
  `defaults.base_budget` de `.opencode/config/token_budgets.yaml` (2048) y
  reporta INFO; el WARN solo queda si no hay budget explicito ni default.
- **COST-002**: separa unidades (`max_tokens` vs `max_cost_usd`) y verifica el
  uso contra el default en vez de saltarse la comprobacion.

### Added

- **Ciclo 44 (2026-12-02)**: follow-ups viables implementados: cursores fase 2
  (SPEC-0222, `heap_for_each_from` + RowLocator), spill RIGHT/FULL (SPEC-0223),
  pgwire auth/TLS (SPEC-0224), CAST/CONCAT (SPEC-0225) y ORDER BY top-k en
  streaming (SPEC-0226). 14 ACs nuevos; suite 241/1358.
- **Ciclo 43 (2026-12-02)**: research SOTA
  (`docs/research/frontier-2026-12-02-heavy-gaps.md`) y specs amplias para los
  gaps pesados: WASM prepared (SPEC-0215), HNSW paralelo/NN-descent
  (SPEC-0216), cursores reanudables (SPEC-0217), spill de hash join (SPEC-0218),
  Arrow Flight (SPEC-0219), adapters externos (SPEC-0220) y auditoria PQC
  (SPEC-0221). **Cursores reanudables (SPEC-0217) implementados**:
  `Database::cursor` + `ResultCursor::fetch(n)` con snapshot MVCC,
  `LIMIT`/`OFFSET`/`max_result_rows` y sin materializar el resultado (3 tests
  de aceptacion verdes). **HNSW bulk (SPEC-0216) implementado**:
  `insert_batch_parallel` con NN-Descent determinista por hilos, capa 0
  simetrizada, capas superiores y fallback secuencial; recall@10 0.998 vs
  0.993 y 4 ACs verdes (objetivo de speedup 2x queda para bench release). **WASM prepared (SPEC-0215) implementado** en host, `wasm32-wasip1` y
  navegador puro: `WasmSession` envuelve el `Database` real (WAL/MVCC/prepared),
  LRU acotada, `skip_lock`/fsync sin `try_clone`; reactor WASI
  (`ruscadb-wasm-wasi`) + shim `@bjorn3/browser_wasi_shim` + VFS IndexedDB en
  `bindings/browser` con demo, shim vendorizado y tests de recarga; demo validada
  en Chromium real (SELECT preparado persiste tras reload). Las otras 4 specs quedan
  `proposed/stub` con ACs y stubs `#[ignore]`.
- **Ciclo 42 (2026-12-02)**: AST completo en prepared para `SELECT` con
  joins/agregados/ventanas/set-ops/CTE/derivadas/subconsultas, DML y
  `ON CONFLICT` con `$n`/`?`; solo cae a texto si el parser no produce sentencia
  bindeable.
- **Ciclo 41 (2026-12-01)**: SBOM CycloneDX determinista desde `cargo metadata`
  (`scripts/generate_sbom.py`) y publicación como asset del release; gate y
  tests de release actualizados.
- **Ciclo 40 (2026-12-01)**: reclamación de páginas en `drop_index`/`drop_table`
  (heap e índices a la free-list persistida) y `create_table` reutiliza la
  free-list; ingesta Arrow IPC stream/file atómica (`insert_arrow_ipc`);
  AC-0205-03 / AC-0207-03 / AC-0212-13.
- **Ciclo 39 (2026-12-01)**: wrappers batch Python/Node (`begin`,
  `insert_batch`, `insert_batch_jsonl`), SBOM CycloneDX como asset del release y
  verificación de assets (checksums consolidados).
- **Ciclo 38 (2026-11-30)**: **SPEC-0213** checklist de release:
  `docs/release-checklist.md` (versión/gates/ABI/bindings/benchmarks/assets),
  `docs/release-benchmarks.md` (recall@5/p50) y
  `scripts/check_release_checklist.py --dry-run` como gate offline; los pasos
  de tag/push quedan declarados como operativos.
- **Ciclo 37 (2026-11-30)**: **SPEC-0211 + SPEC-0212** paridad de escritura:
  `ruscadb_begin` / `ruscadb_insert_batch` agrupan N filas en una transacción
  (un `fsync`, una carga de catálogo y un build por lote) con atomicidad
  por staging; `ruscadb_prepare` / `ruscadb_execute_prepared` /
  `ruscadb_prepare_free` exponen prepared statements con parámetros tipados y
  LRU 128; `SELECT`/DML simples con `$n` o `?` reutilizan el AST; el lexer
  acepta vectores en notación científica (`1e-05`, `1e+20`);
  wrapper Python con `prepare`/`execute_prepared`/`Connection`. Extensión:
  Node prepared, HNSW `insert_batch`, `insert_arrow_batch` (RecordBatch) y
  `ruscadb_insert_batch_jsonl` con spill O(chunk); control de memoria con
  `max_memory_bytes` (ResourceLimit `batch_staging`) y tope inline de 64 MiB en
  el C-ABI.
- **Ciclo 36 (2026-11-05)**: **SPEC-0210** streaming de resultados:
  `Database::execute_stream(query, callback)` recorre el heap fila a fila
  (memoria O(1), parada temprana con `Ok(false)`) aplicando visibilidad MVCC,
  `WHERE`, `OFFSET`, proyección y `LIMIT`; `heap_for_each` comparte el parseo de
  páginas con `heap_scan`. Las formas materializantes (JOIN, agregados,
  `ORDER BY`, `DISTINCT`, KNN/TRAVERSE, ventanas, derivadas) se rechazan con un
  error que remite a `execute()`.
- **Ciclo 35 (2026-11-05)**: **SPEC-0209** DDL en RQL: `DROP INDEX
  tabla.columna` y `DROP TABLE tabla` (lexer/AST/parser/executor/WASM),
  reutilizando `drop_index`/`drop_table`; tests AC-0209-01/02.
- **Ciclo 34 (2026-11-05)**: **SPEC-0208** disponibilidad de
  release/instalación: validador offline de matriz target→asset, fallback
  `cargo install --git ... --locked` en instaladores, docs con `--dry-run`.
- **Ciclo 33 (2026-11-04)**: **SPEC-0207** `Database::drop_table` (catálogo,
  idempotente, limpia índices/primary/stats/plan cache); recrear empieza limpio.
  Tests AC-0207-01/02.
- **Ciclo 32 (2026-11-04)**: **SPEC-0206** `ANALYZE <tabla>` en RQL
  (lexer/AST/parser/executor/WASM), requiere write y reusa `Database::analyze`;
  tests AC-0206-01/02.
- **Ciclo 31 (2026-11-04)**: **SPEC-0205** `Database::drop_index` elimina el
  índice del catálogo (idempotente), invalida stats/plan cache y el planner cae
  a `FullScan`; tests AC-0205-01/02.
- **Ciclo 30 (2026-11-04)**: **SPEC-0204** `Database::explain_analyze`
  (`ACTUAL_ROWS`/`ACTUAL_TIME_MS`); cardinalidad de join con stats
  (`JOIN_ESTIMATED_ROWS`, AC-0201-05) y ANALYZE invalida solo la caché de
  planes, no las stats de otras tablas.
- **Ciclo 29 (2026-11-04)**: implementada **SPEC-0203** (caché de planes LRU
  acotada a 64, invalidada por DML/ANALYZE/DDL vía época, contadores
  hits/misses; `EXPLAIN` no la consume). Tests AC-0203-01..03.
- **Ciclo 28 (2026-11-04)**: completado el metadata de specs: 130 specs
  `implemented` sin `maturity` pasan a `real`; `check-specs` ahora **exige**
  `maturity` (197/197 reales). Índice regenerado y madurez de docs a L3.
- **Ciclo 27 (2026-11-04)**: implementada **SPEC-0201** (estadísticas de tabla
  con histograma, sidecar atómico e invalidación; planner por coste para
  `IndexScan`/`FullScan`; `IndexNestedLoop`/`HashJoin` por coste; EXPLAIN con
  `ESTIMATED_ROWS`/`COST`/`STRATEGY`/`STATS`). Tests AC-0201-01..04 + persistencia.
- **Ciclo 26 (2026-11-04)**: implementada **SPEC-0202** (Bearer auth en
  `metrics-http` con comparación constante y TLS opcional `metrics-http-tls`
  con rustls, fail-closed y `close_notify`); tests AC-0202-01..04 y docs de
  operación.
- **Ciclo 25 (2026-11-04)**: specs propuestas **SPEC-0201** (planner por coste
  y estadísticas de tabla) y **SPEC-0202** (TLS + Bearer auth en
  `metrics-http`), con ACs testeables y scaffold RED `#[ignore]`; enlazadas
  desde el backlog y el roadmap.
- **Ciclo 24 (2026-11-03)**: análisis de alternativas aplicado al backlog
  (`hash join spill`, sort-merge, cost planner, streaming, pgwire TCP, TLS/auth,
  KMS/HSM, mdBook/Vale/EN) con decisión, coste y disparador; research docs
  enlazados desde el índice de documentación y el roadmap.
- **Ciclo 23 (2026-11-03)**: hash join para igualdad sin índice en el lado
  interior (`O(n·m) → O(n+m)`), con semántica INNER/LEFT/RIGHT/FULL y `NULL`
  intacta; gate de escalado 10k×10k < 5 s (SPEC-0200, AC-0200-01/02).
- **Ciclo 22 (2026-11-03)**: documentación refactorizada con arquitectura
  Diátaxis y fuentes canónicas (`docs/README.md`), documentos pre-proyecto
  movidos a `docs/archive/`, roadmap con TOC y estado sin duplicar conteos, y
  gate `scripts/check_docs.py` (enlaces, rutas personales, fences e índice)
  cableado en CI y Gate T1 (SPEC-0199, AC-0199-01..03).
- **Ciclo 21 (2026-11-03)**: `llvm-tools-preview` instalado vía rustup (1.97.1
  pin y 1.99.0); cobertura local medida (core 84.9 %, txn 97.0 %, wal 94.0 %,
  gate PASS). Fix de portabilidad en `coverage_gate.py`: normaliza `SF:` con
  `\` de Windows, con fixture/test `windows_paths_are_normalized`.
- **Ciclo 20 (2026-11-03)**: ronda de robustez. Métricas: nombres saneados
  contra inyección de líneas, request HTTP incremental (hasta `\r\n\r\n` con
  tope de 8 KiB) y `set_nonblocking(false)` en sockets aceptados. `bench-gate`:
  umbrales finitos `0..=100` y tope de 8 MiB por JSON. Bindings: context
  manager `open_database` (Python) y `withDatabase` (Node), usados por la
  conformance; CI de conformance en ubuntu+windows con `shell: bash`. RCU:
  `retired_len` recupera de mutex envenenado. Tooling: `scripts/check_disk.py`
  (preflight de disco) y guard de CI para el job `conformance`.
- **Ciclo 19 (2026-11-03)**: auditoría frontier de SPEC-0194..0198
  (`docs/research/frontier-2026-11-03-spec-audit.md`). Aplicados los huecos:
  fixture de conformance tipado (Float/Text/Bool/NULL + error) con
  normalización JCS de flotantes integrales (AC-0196-05), gate `bench-gate`
  endurecido contra cobertura reducida y reportes inválidos (AC-0198-05) y
  gate determinista N/2N/4N por conteo de comparaciones para
  `O(N²)→O(N log N)` (AC-0194-04). Hash común py/node actualizado a
  `c66d25c5…`. **SPEC-0197** endurecida: 405 con `Allow`, registry vivo vía
  `bind_shared` y límite de 8 handlers concurrentes con 503 (AC-0197-04/05).
- **Ciclo 18 (2026-11-02)**: implementadas SPEC-0194 (`BTreeSet`/`HashSet` en
  gc/free-list/columnar), SPEC-0195 (`reap` purga versiones abortadas y acota
  `aborted`), SPEC-0196 (conformance Python/Node con hash común
  `981aadaa…`, tamper gate en CI y WASM parse-level), SPEC-0197
  (`metrics-http`, scrape Prometheus opt-in) y SPEC-0198 (recall@10, grafos,
  workload SQL y gate `xtask bench-gate` con umbrales de QPS/p95).
- **Ciclo 17 (2026-11-02)**: auditoría de madurez por funcionalidad
  (`docs/RuscaDB-maturity.md`) y 5 specs de mejora: SPEC-0194 (sets en hot
  paths, O(n²)→O(n log n)), SPEC-0195 (reclaim de `aborted` MVCC), SPEC-0196
  (conformance py/node/wasm), SPEC-0197 (endpoint HTTP Prometheus) y SPEC-0198
  (benchmarks ANN/LDBC/SQL). Research en
  `docs/research/frontier-2026-11-02-ruscadb-maturity.md`; scaffold RED en
  `crates/ruscadb/tests/gap_specs.rs`.
- **SPEC-0180 (2026-11-02)**: `post_quantum_crypto` implementada — ML-KEM-768
  (FIPS 203) con `libcrux-ml-kem` formalmente verificado, híbrido
  X25519+ML-KEM con SHA-256, keystore `pq_keys` y KAT ACVP. Feature
  `post-quantum` OFF por defecto; auditoría externa pendiente.
- **SPEC-0193 (2026-11-02)**: `edge_properties` implementada — aristas con
  payload JSON y `ts_unix` inmutable, idempotencia por `(from,label,to)` y
  `ON CONFLICT DO NOTHING | DO UPDATE SET payload`; tabla interna
  `__ruscadb_edge_meta` con índice `edge_id` (sin cambiar el postcard de
  `Edge`), `Catalog::save_pages` para transacciones explícitas y rollback
  observable vía `Snapshot`/`TxnManager`. 7 tests SQL en
  `crates/ruscadb/tests/edge_properties.rs`.

- **Ciclo 15 (2026-11-01)**:
  - **SPEC-0192**: `cargo xtask gc [--apply] [--all] [--max-age-hours N]
    [--json]` recolecta artefactos regenerables (`target/`, `mutants.out*`,
    `coverage`, `crates/*/target`, perfiles de cobertura) con allowlist,
    dry-run por defecto, política de antigüedad y reporte JSON. `ci.yml` y
    `nightly.yml` lo ejecutan tras los tests (`if: always()`).

- **Ciclo 14 (2026-11-01)**:
  - **SPEC-0162/0163/0165/0185/0186**: cableado real de tablas derivadas
    (`FROM (subquery) AS alias`), CTE recursivo (`WITH RECURSIVE`), funciones
    de ventana (`OVER`), `RELATE` + paths de grafo encadenados (BFS) y
    `execute_script` con `LET`/`IF`/`RETURN`. Tests SQL en
    `crates/ruscadb/tests/rql_frontier.rs`.

- **Ciclo 13 (2026-11-02)**:
  - **SPEC-0189 AC-02**: `query_timeout_ms` aplicado al `QueryBudget`
    (0 = deadline inmediato); `max_memory_bytes` documentado como pendiente.
  - **SPEC-0191**: `ruscadb migrate --db <ruta> check` compara
    `schema_version` con `CURRENT_SCHEMA_VERSION`; test CLI.

- **Ciclo 12 (2026-11-02)**:
  - **SPEC-0189**: `DbConfig::max_result_rows` (truncado real); `query_timeout_ms`
    y `max_memory_bytes` reservados/documentados.
  - **SPEC-0190**: conformance baseline `tests/conformance/basic.json` ejecutado
    por Rust con comparación canónica.
  - `docs/formats.md` con RCOL1/RHNSW1/WAL/RCRD1 (migrate queda fase 2).

- **Ciclo 11 (2026-11-02)**:
  - **SPEC-0188**: `Database::doctor() -> DoctorReport` y CLI
    `ruscadb doctor --db <ruta> --json`; `Database::metrics()` con queries,
    filas, cache hits/misses y bytes de WAL.

- **Ciclo 10 (2026-11-02)**:
  - **SPEC-0187**: `CrdtSyncReal::{to_bytes, from_bytes}` (`RCRD1`),
    `Database::last_tx_id()`, manifiesto `ruscadb::FEATURES` y
    `contract::{fingerprint, fingerprint_hex}`.

- **Ciclo 9 (2026-11-02)**:
  - Investigación SurrealDB (`docs/research/surrealdb-2026-11-02.md`): RELATE,
    paths de grafo, LET/IF/RETURN, LIVE fuera de alcance.
  - **SPEC-0185/0186** propuestas (`proposed`/`stub`): RELATE + paths BFS
    O(V+E) y variables de sesión/IF/RETURN con contexto por query.
  - Auditoría reproducible `cargo xtask audit` (ACs sin test, stubs, `todo!`).

- **Ciclo 8 (2026-11-02)**:
  - **SPEC-0161**: cableado real de `IN`/`BETWEEN`/`LIKE`/`ILIKE`/`COALESCE`/
    `NULLIF` al parser/executor, con 3VL y tests SQL.
  - **SPEC-0164**: `UNION [ALL]`/`INTERSECT`/`EXCEPT` reales
    (`Statement::SetOp`, clave canónica + `BTreeSet`).
  - **Subqueries**: `IN (SELECT ...)`, escalar `(SELECT ...)` y `[NOT] EXISTS`
    no correlacionados cableados en `executor/subquery.rs`; solo `FROM (subquery)`
    pendiente.
  - **Auditoría**: 0 `todo!`/`unimplemented!`; 0 ACs sin test. `SPEC-0162/0163/
    0165` se reclasifican a `accepted`/`stub` (eran helpers sin parser).

- **Ciclo 7 (2026-11-01)**:
  - **SPEC-0183**: `OR`, `NOT`, `IS [NOT] NULL` y `NULL` literal con lógica SQL
    de tres valores (Kleene); `WHERE` solo conserva `TRUE`. `DISTINCT` pasa de
    `O(n²)` a `O(n·k·log n)` con clave canónica y `BTreeSet`.
  - **SPEC-0184**: `Database::{prepare, prepare_typed, execute_prepared}` y
    `RuscaError::code()` con códigos estables (`RQL_PARSE`,
    `COLUMN_NOT_FOUND`, `TYPE_MISMATCH`, ...).
  - **Research**: `docs/research/frontier-2026-11-01.md` con 3VL, prepared,
    histogramas y worst-case optimal joins.

- **Ciclo 6 (2026-11-01)**:
  - **SPEC-0182** `CASE` dentro de agregados (`SUM/AVG/MIN/MAX(CASE ...)`) y
    literales booleanos en `WHERE` (`= TRUE/FALSE`, columna desnuda,
    `IS [NOT] TRUE/FALSE`).
  - **P1.1** `ColumnarTable::{write_rcol1, read_rcol1}` (round-trip `RCOL1`/ALP).
  - **P1.3** `Database::insert_with_vector` / `insert_with_embedding`: asocia un
    embedding a una fila relacional; `KNN` lo resuelve sobre `Record.vector`.
  - **P1.2** `Database::with_isolation(IsoLevel)`: `ReadCommitted` refresca por
    lectura; `Snapshot` fija el snapshot en `begin`; `Serializable` activa SSI.
  - **Refactor** `executor.rs` en 7 submodulos cohesivos (max. 630 lineas).
  - **Tooling** los guards de arquitectura, unsafe, specs, indice, mutacion,
    commits y changelog pasan a `cargo xtask` (Rust); se retiran los scripts
    Python equivalentes.

- **Ciclo 5 (2026-10-30)**:
  - **SPEC-0181** `knn_modes`: `KNN ... USING AUTO|QUANTIZED|FILTERED|EXACT` en
    RQL y `ruscadb_search_quantized` / `ruscadb_search_filtered` en la C-ABI
    (JSON de resultados; errores de contrato ABI).
  - **SPEC-0110** `columnar` en disco: contenedor `RCOL1` con **ALP** en
    flotantes, FOR + bit-packing en enteros, etiquetado para texto/NULL/bool y
    escritura atomica; validacion de magia/version/cotas/truncamiento.
  - **Mutacion T3**: `cargo xtask mutation-score` agrega los shards y el job
    `mutation-score` de nightly **falla** si el score global < 85 %.
- **Changed**: `post-quantum` sale de `default` (el placeholder ML-KEM solo se
  compila con la feature explicita o `--all-features`), alineado con SPEC-0180.
- **Docs**: roadmap, research y gap register sin marcas `stub` obsoletas.
- **Ciclo 4 (2026-10-30)**: los 7 ultimos modulos `stub` pasan a `maturity:
  real` (0 stubs restantes en `check_specs.py`):
  - **SPEC-0131** `concurrent_txn`: `ConcurrentTxnManager` delega en
    `TxnManager`; first-committer-wins devuelve `WriteConflict`.
  - **SPEC-0139** `branching`: `BranchManager` sobre `CowBTree` persistente;
    `fork_from` `O(1)`, merge por union con prioridad al destino.
  - **SPEC-0137** `vle`: contenedor single-file `RUSCVLE1` con checksum
    FNV-1a, validacion de cotas y deteccion de truncamiento/bit-flips.
  - **SPEC-0151** `async_io`: `Future` + `poll_read` en memoria (sin Tokio).
  - **SPEC-0150** `simd`: 4 acumuladores + suma compensada de Neumaier; sin
    intrinsics (auto-vectorizacion, `is_hardware_simd() == false` honesto).
  - **SPEC-0136** `lance_format`: contenedor columnar propio `RLNC1` con
    round-trip exacto; no compatible con Lance ni con ALP/FastLanes.
  - **SPEC-0113** `pgwire`: codec wire v3 con longitudes **big-endian**;
    `handle_query`; el `TcpListener` queda en el adapter.
- **SPEC-0076** (Ola 0): lock cross-proceso — `LockGuard` RAII sobre sidecar
  `<data>.lock` con `std::fs::File::try_lock` (MSRV del workspace → 1.89);
  segunda apertura (mismo u otro proceso) devuelve `RuscaError::DatabaseInUse`
  con la ruta; drop libera el lock. Test multi-proceso real.
- **SPEC-0077** (Ola 0): migración forward-only de esquema — `Manifest::load`
  diferencia `SchemaVersionTooNew` (fichero válido, binario viejo) de
  `CorruptManifest` y `MigrationFailed`; runner atómico `tmp+rename` con
  registro `[(from,to,apply)]` y `migrate_plan()` dry-run. AC-0019-02
  actualizado.
- **SPEC-0078** (Ola 1): estabilidad de API — `#[non_exhaustive]` en
  `RuscaError`, `RUSCADB_ABI_VERSION` + `ruscadb_version()` en la C-ABI y
  workflow nuevo `semver.yml` con `cargo-semver-checks` contra baseline git
  (sin crates.io, el workspace es `publish = false`).
- **SPEC-0079** (Ola 1): política de cobertura multi-scope —
  `coverage_gate.py` acepta varios `--scope` con umbral propio e imprime % por
  crate; CI gatea core ≥ 80 %, txn ≥ 90 % y wal ≥ 90 % (medido 96.5/96.6 %);
  política documentada en `docs/verification.md`.
- **SPEC-0084** (Ola 1): docs de operación — runbook `docs/operacion.md`
  (lock, migración, backup, claves, troubleshooting) y `SECURITY.md` alineado
  con el código real (se retiran afirmaciones falsas: BLAKE3, cargo-vet,
  cargo-geiger, AES-256-GCM, secrecy; se conservan las verificadas: SBOM,
  cargo-deny, cargo-audit, gitleaks, miri, ASan).
- **SPEC-0080** (Ola 2): observabilidad — spans `tracing` en `commit`,
  `checkpoint`, `page_fault` y `lock_wait` (no-op ~1.2 ns sin subscriber) y
  feature `metrics` (default OFF) que registra latencia de commit e hit-rate
  del buffer pool; tests con collector local en ambas configuraciones.
- **SPEC-0085** (Ola 2): reclamación de storage — free-list persistida en el
  manifiesto (serde con default, compatible hacia atrás) que `allocate()`
  consume antes de crecer el fichero; `reap()` da de alta las páginas
  purgadas en el mismo commit atómico que retira los locator (crash-safe: no
  puede reasignarse una página viva); GC de derivados `remove_nodes` (CSR) y
  `drop_document` (FTS) cableado desde reap sin cambiar resultados de filas
  vivas.
- **SPEC-0086** (Ola 2): catálogo sin techo de 64 KiB — formato v2 con
  superblock de 24 B y cadena de páginas de overflow pagadas con el bump
  `next_page` compartido con el heap (patrón SPEC-0071, sin colisiones por
  construcción); v1 (≤16 páginas) carga sin migración; techo residual u32
  con error actionable.
- **SPEC-0081** (Ola 2): group commit — `FsyncPolicy{Full,Normal}` en el WAL
  con writer thread *greedy-pipelined* (arXiv:2606.18187): `Full` (default)
  fsync por commit idéntico al histórico; `Normal` coalesce los fsyncs
  pendientes en grupos y ack **solo tras** el fsync de su grupo (nunca
  confirma no durable); drenaje+unión en `Drop` sin deadlock; contador de
  fsyncs expuesto. Crash-harness con proceso hijo real + `kill` en mitad de
  un grupo (prefijo acknowledged completo, cola truncada).
- **SPEC-0082** (Ola 3): gates estadísticos SLO — `slo_gate.py` (solo stdlib,
  semilla fija) sustituye ratios de umbral fijo por Mann-Whitney direccional
  (p < 0.002, Bonferroni ≈ 25 métricas), bootstrap pareado 10k para deltas de
  recall y calibración A/A (noise floor de runners CV ≈ 2.7 %); contrato
  0/1/2 ruidoso; workflow `slo.yml` en PR compara criterion de la base del
  PR vs HEAD **en el mismo runner** (test z de Welch `--criterion-pair`);
  fixtures versionados + tests `test_ac_0082_*`.
- **SPEC-0083** (Ola 4): embeddings estáticos — feature `static-embeddings`
  (default OFF) con `model2vec-rs` 0.3 (`local-only` + `fancy-regex`: sin
  red, sin C) que carga safetensors locales (`potion-base-8M`); `StaticEmbedder`
  implementa `Embedder` (dim fija, L2 por contrato, determinista) con error
  WHAT+WHY+WHERE si falta el modelo. **Enmienda ADR-016**: pesos estáticos
  SÍ, runtimes (Candle/ONNX) NO.   Tests sin red con fixture safetensors
  mínimo generado por el propio test.
- **SPEC-0087** (Ola 4): examples ejecutables — tres ejemplos sobre la
  fachada (`quickstart`, `vector_search`, `graph_traverse`) con `main`
  sin `unwrap` (WHAT+WHY+WHERE + exit 1) y lógica en `run()`; el test de
  humo los **ejecuta como binario real** (exit code + salidas
  deterministas validadas) y la nueva guía `docs/api_guide.md` documenta
  cada ejemplo con su comando `cargo run --example ...`.
- **SPEC-0088** (Ola 4): hardening P2 — servidor MCP **sin sesión por
  defecto**: todo método de datos devuelve `-32001` hasta el handshake
  `session/auth`, con tokens AEAD `v1.<kid>.<nonce>.<ct>` sellados por
  el keystore KMS-lite nuevo (`ruscadb-crypto::keystore`: rotación =
  revocación inmediata, persistencia atómica con permisos 0600 en unix,
  re-export `Keystore` desde la fachada); 4 AC de integración
  (`mcp_auth.rs`) y `SECURITY.md` con el modelo de amenaza.
- **Plan de producción Olas 0–4 (SPEC-0076..0088)**: roadmap actualizado tras
  la auditoría *production readiness* (2026-10-12, veredicto «NO apto para
  producción») y el research de frontera correspondiente (§3): lock
  cross-proceso, migración forward-only, API stability + semver CI, coverage
  por crate, observabilidad, group commit, gates SLO estadísticos, reclusión
  de storage, catálogo ampliado, docs de operación, examples, hardening P2 y
  embeddings estáticos (`model2vec-rs`).

- **F0 — Fundación**: workspace Cargo hexagonal, plantilla `specs/` SDD,
  `cargo xtask trace`, gates T1/T3, presupuesto de `unsafe` y `deny.toml`.
- **F1 — Storage/WAL/MVCC**: `ruscadb-core` (dominio), `ruscadb-storage`
  (buffer pool LRU-K + `PagedFile`), `ruscadb-wal` (frames CRC32C, recovery,
  group commit) y `ruscadb-txn` (snapshot isolation + manifiesto versionado).
- **F2 — Query engine (RQL)**: `ruscadb-query` (lexer, parser, IR y `Display`)
  y su ejecución en la fachada: `SELECT`/`WHERE`/`LIMIT`, DML
  (`INSERT`/`UPDATE`/`DELETE`), `ORDER BY`, `GROUP BY` + agregados, operadores
  de documento `->`/`@>` y `MATCH` de texto completo.
- **F3 — Índices y grafos**: `ruscadb-vector` (HNSW), `ruscadb-fvs` (filtrado
  híbrido pre/in/post e iFVS), `ruscadb-graph` (CSR + algoritmos), `ruscadb-fts`
  (índice invertido + BM25) y `ruscadb-btree` (B+tree ordenado).
- **F4 — Multimodal/IA/time-series**: `ruscadb-multimodal` (blob store CAS con
  GC y barrier R7), `ruscadb-ai` (embeddings locales), `ruscadb-ts`
  (time-series: bucketing, ventanas, remuestreo, percentiles, rate) y versionado
  de embeddings.
- **F5 — Bindings**: `ruscadb-ffi` (C-ABI), `ruscadb-py`, `ruscadb-node` y
  `ruscadb-wasm`.
- **F6 — Hardening/Release**: cifrado en reposo XChaCha20-Poly1305 + Argon2id,
  endurecimiento de CI (fuzzing continuo, differential tests, cross-platform),
  SBOM y supply chain.
- **SPEC-0001..0062**: 62 specs SDD (`specs/*.md`), cada AC trazado a un test
  `test_ac_XXXX_NN_*` verificado por `cargo xtask trace`.
- **SPEC-0051**: `GROUP BY` multi-clave + `HAVING` (`COUNT`/`SUM`/`AVG` con
  `AND`; `HAVING` sin `GROUP BY` es `ParseError`).
- **SPEC-0052**: `INNER JOIN` de dos tablas por igualdad simple (nested-loop
  con lookups al índice primario; no-equi rechazado con error accionable).
- **SPEC-0053**: modelo loom del MVCC (commits concurrentes sin pérdida,
  atomicidad del snapshot).
- **SPEC-0055**: contención MVCC c=64 sin pérdidas, first-committer-wins con
  error `WriteConflict`, `retry_on_conflict` con backoff acotado y métrica
  `dead_versions` para el reaper.
- **SPEC-0056**: harness crash-recovery del WAL (hijo + kill pre/post `sync`,
  tail rasgada truncada, replay idempotente).
- **SPEC-0058**: budget duro de RAM para HNSW (`ResourceLimit` con estimado)
  + índice plano cuantizado (1 B/dim) con recall@10 ≥ 0.95.
- **SPEC-0054**: límites del planner pre-ejecución (profundidad AST ≤ 64,
  budget de complejidad `ResourceLimit`, `LIMIT` implícito 1000, timeout
  cooperativo `QueryTimeout` y `EXPLAIN` con aviso de full-scan R9).
- **SPEC-0057**: time-series cableado en la fachada (`ts_api`): `ts_bucket`
  alineado a `time_bucket` y `ts_window` deslizante con agregados
  `count/sum/min/max/avg`, columna no temporal rechazada con error accionable.
- **SPEC-0059**: benches criterion de regresión (point-read indexado, ingest
  blob 1 MiB, group-commit WAL c=64, latencia HNSW k=10) con baseline
  versionada (`benches/baselines/initial.md`), job `benches` alert-only en
  nightly y guard que exige su presencia.
- **SPEC-0061**: gate T2 determinista — jobs `mutation-diff` (MS ≥ 70 % sobre
  el diff, solo PR) y `coverage` (core ≥ 80/70) en `ci.yml` + `cargo xtask
  contract` (marcadores `@spec` y estados de specs bidireccionales).
- **SPEC-0060**: revalidación de ADR-001 con un spike `TableProvider` de
  DataFusion detrás de la feature `datafusion` (OFF por defecto, árbol
  34→894 crates): paridad de scan y differential `WHERE`/`ORDER BY`/proyección
  probados, y veredicto ADR-013 publicado en la tabla §4.6 del roadmap.
- **SPEC-0062**: hardening operativo — `Database::integrity_check()` (CRC32C
  del WAL con `ruscadb_wal::verify` que distingue corrupción de cola rasgada,
  coherencia del heap y cobertura del índice vectorial) + shadow reads
  (`set_shadow_reads`/`shadow_report`): cada KNN se re-verifica contra el
  oráculo exacto `ruscadb_vector::distance` sin alterar el resultado servido.
- **SPEC-0063**: búsqueda híbrida término+vector — `Database::hybrid_search`
  con fusión **RRF** (inversión de rango ponderada, K=60, N=k×4) y re-scoring
  late-interaction por overlap de términos (proxy de MaxSim, TRF
  arXiv:2508.01405), degradación graceful a BM25/KNN puros (`Bm25Only`/
  `KnnOnly`) y API aditiva sin tocar `execute`.
- **SPEC-0064**: gates de ingesta + registry persistible —
  `IngestionPolicy { max_record_bytes, require_registry }` (por defecto abierta)
  con rechazo `ResourceLimit`/`InvalidConfig`, y `ModelRegistry` persistido en
  `<data>.models.json` (sobrevive al reopen).
- **SPEC-0065**: caché semántico de KNN (hit por coseno ≥ 0.8 sobre el
  embedding de consulta; OFF por defecto) + `CostReport` (queries, filas y
  nanos acumulados, reseteable).
- **SPEC-0066**: RBAC por rol de instancia (`Read`/`Write`/`Admin`, default
  Admin) con `RuscaError::PermissionDenied` accionable + audit en memoria
  (OFF por defecto, `audit_trail`/`clear_audit`).
- **SPEC-0067**: pipeline de blobs — cola FIFO (`blob_pipeline_enqueue`/
  `drain`/`status`) con análisis síncrono (tamaño, media type inferido,
  `chunk_count` a 4 KiB) sin mutar el blob.
- **SPEC-0068**: crate **`ruscadb-mcp`** (22.º crate del workspace) — servidor
  MCP por **stdio** (JSON-RPC 2.0) con tools `query`/`tables`/
  `integrity_check`; sin dependencias de red (solo `serde_json`).
- **SPEC-0069**: coherencia del caché semántico — invalidación de entradas en
  toda mutación (insert/insert_many/update/delete), **firma de query** (tabla,
  `k`, `WHERE`, `LIMIT` con el vector enmascarado) y coseno que rechaza
  dimensiones distintas.
- **SPEC-0070**: endurecimiento del camino de escritura — `insert_many`
  (camino del `INSERT` SQL) con RBAC + gates + allowlist, `Database::delete`
  con `require_write`, servidor MCP de **solo lectura** (guard DML) y audit con
  **reloj monótono** estrictamente creciente + notificaciones JSON-RPC sin
  respuesta.
- **SPEC-0071**: robustez miscelánea — re-scoring híbrido sobre todo el top-k
  (scores en una sola escala), registry atómico sin estado parcial (y ruta
  correcta `<data>.models.json`, sin doble extensión), contador de jobs
  saturante y **batch JSON-RPC** en el servidor MCP.
- **SPEC-0072**: reranker real por **late-interaction** (ColBERT-style) con
  **hash embeddings** deterministas (Svenstrup 2017): `MaxSim(q,d) = Σᵢ maxⱼ
  cos(qᵢ,dⱼ)` sustituye el proxy de overlap, sin runtime externo (coherente
  con ADR-016).
- **SPEC-0073**: audit **persistente** append-only en `<data>.audit.jsonl`
  (patrón WAL: CRC32C por línea, tolerancia a corrupción, rotación por tamaño),
  cargado al abrir.
- **SPEC-0074**: **overflow pages del heap** — filas mayores que la página
  (4 KiB) se guardan como cadena de páginas de desbordamiento con stub en el
  slot base (round-trip, update/delete y replay WAL verificados).
- **SPEC-0075**: MCP con **escritura opt-in** (`McpServer::read_write`, RBAC
  propagado) y **resources** (`ruscadb://table/<name>` con `resources/list` y
  `resources/read`).

### Fixed

- **FTS (regresión cazada por el proptest del CI)**: `tokenize` no era
  idempotente ante el lowercase Unicode (`"İ"` indexaba como `"i̇"` y la
  consulta se partía en `"i"`), de modo que un documento podía no recuperarse
  por sus propios términos. Ahora el lowercase se aplica **antes** de segmentar
  y los diacríticos combinantes (Mn) se descartan: `tokenize(token) == token`.
- **Determinismo del KNN con filtro (también cazado por el proptest del CI)**:
  `search_layer` de HNSW ordenaba solo por distancia y `post_filter_indexed`
  hacía `take(k)` sobre ese orden, así que los empates salían en orden
  arbitrario del `BinaryHeap` (`GOT=[0,3]` vs esperado `[0,1]`). Ahora hay
  desempate por id de inserción, alineado con el resto de rutas (FVS/iFVS);
  regresión determinista `knn_postfilter_ties_are_deterministic` + seed
  proptest versionada.

- **SPEC-0089** (Ola 5): automatización de releases y validación de
  CHANGELOG/commits — `cargo xtask check-commits` (Conventional Commits sobre
  rangos/ficheros) y `cargo xtask check-changelog` (`[Unreleased]` + sección
  versionada del tag, con `--notes-out`); job `commits` (solo PR) en `ci.yml`
  y `release.yml` que publica el GitHub Release al empujar un tag `v*` (notas
  del CHANGELOG + SBOM CycloneDX; `contents: write` solo al publicar).
- **SPEC-0090** (Ola 5): job `msrv` en `ci.yml` que compila con el piso
  `rust-version` (1.89) y `cargo check --workspace --all-features --locked`;
  `check_ci_config.py` compara el job contra `rust-version` (fuente única).
- **SPEC-0091** (Ola 6): escritura MCP estructurada — `Database::update(table,
  id, scalars)` actualiza escalares de una fila viva por `RecordId` (parcial,
  validando el esquema y reutilizando la ruta de índices del `UPDATE ... WHERE`
  vía `persist_row_update`); tools MCP `update`/`delete` **solo** con
  `McpServer::read_write`, que delegan en la fachada (sin componer SQL), aplican
  el RBAC de la `Database` (-32000 con rol `Read`) y validan `RecordId`
  (-32602). `tools/list` las publica solo en modo escritura.
- **SPEC-0092** (Ola 6): reporte explícito de cobertura de **ramas** (BRDA) —
  `scripts/branch_coverage_report.py` reutiliza el parser de
  `coverage_gate.py` y el `lcov.info` del gate, cita la rama por scope y por
  crate (peor a mejor), aplica `--min-branch` y vuelca `--json-out`; el job
  `coverage` de `ci.yml` sube el artefacto `branch-coverage-report` y
  `check_ci_config.py` lo valida.
- **SPEC-0093** (Ola 6): persistencia del caché semántico — `Database::close`
  escribe `<data>.cache.json` (versión 1, escritura atómica `tmp`+`rename`) y
  `Database::open` lo restaura *best-effort* (fichero ausente/corrupto/versión
  desconocida ⇒ caché vacío, nunca falla la apertura); una mutación retira el
  sidecar y una base cifrada no persiste ni carga el caché en claro
  (`persist_semantic_cache`/`restore_semantic_cache`).
- **SPEC-0094** (Ola 6): gate RED-first — `cargo xtask red <spec>` clasifica la
  salida de `cargo test` (`Red`/`AlreadyPassing`/`Missing`) y exige que los
  tests citados por los ACs de un spec `planned`/`draft` estén en rojo
  (acotado a los crates del spec); job `red-first` (solo PR) que aplica
  `scripts/red_first_gate.py --diff pr.diff` a los specs en curso del diff y
  `check_ci_config.py` lo valida.
- **SPEC-0095** (Ola 6): coherencia de `docs/MVP.md` — alineado con las Olas
  0–6 (lock cross-proceso, `FsyncPolicy`/group commit, `Database::update`,
  catálogo sin techo con overflow, GC de derivados con free-list, caché
  semántico persistente y keystore con rotación) y guard
  `mvp_doc_coherence.rs` que exige las capacidades clave y prohíbe reintroducir
  límites superados (64 KiB, sin rotación, sin GC de derivados).
- **SPEC-0096** (Ola 7): paginación RQL — `LIMIT n OFFSET m` (y `OFFSET n` sin
  `LIMIT`, semántica Postgres); el `OFFSET` se aplica tras `ORDER BY` y antes
  del `LIMIT` (incluido el implícito anti-DoS) en la ruta de escaneo, la de
  agregación (`GROUP BY`) y el `JOIN`; `Display` canónico y errores ruidosos.
- **SPEC-0097** (Ola 7): `SELECT DISTINCT` — deduplica las filas proyectadas
  preservando el orden de primera aparición y se aplica **antes** de
  `OFFSET`/`LIMIT` en las rutas de escaneo, agregación y `JOIN`; `Display`
  canónico (`SELECT DISTINCT ...`) y roundtrip.
- **SPEC-0099** (Ola 7): `LEFT [OUTER] JOIN` (y `INNER JOIN` canónico) — la fila
  exterior sin contraparte se emite una vez con las columnas interiores a `NULL`
  en las rutas indexada y no indexada; `JoinKind` en el AST con `Display`
  canónico (`JOIN`/`LEFT JOIN`).
- **SPEC-0100** (Ola 7): provider LLM del harness — `scripts/llm_provider.py`
  agnóstico con `local` por defecto (**llama.cpp `llama-server`**,
  OpenAI-compatible, sin API key), `openai` para producción (`OPENAI_API_KEY`
  obligatoria) y `ollama` legacy; selección por `RUSCADB_LLM_PROVIDER` con
  overrides CLI; `scripts/llm_judge.py` construye el prompt T2 y
  `--show-config`/`--show-prompt` no tocan la red.
- **SPEC-0101** (Ola 7): compactación de índices derivados — `reap` reconstruye
  HNSW/CSR/FTS desde las filas vivas (`Database::compact_derived_indexes` con
  `rebuild_indexes` *live-aware* en dos pasadas); cierra el límite «sin
  compactación de índices derivados» sin regresión de SPEC-0085.
- **SPEC-0102** (Ola 7): `RETURNING` en DML — `INSERT`/`UPDATE`/`DELETE ...
  RETURNING *|<cols>` devuelven las filas afectadas (valores nuevos en UPDATE,
  valores borrados en DELETE) en lugar de `{"affected": N}`; sin RETURNING el
  contrato no cambia; `RETURNING` vacío es `ParseError`.
- **SPEC-0103** (Ola 7): `RIGHT`/`FULL`/`CROSS JOIN` — `RIGHT [OUTER]` conserva
  las filas interiores sin contraparte (exteriores a `NULL`), `FULL [OUTER]`
  las de ambos lados y `CROSS` el producto cartesiano; `JoinClause.left/right`
  pasan a `Option` (CROSS sin `ON`) con `Display` canónico.
- **SPEC-0104** (Ola 7): varios índices secundarios por tabla — `TableDef`
  guarda una lista de índices (uno por columna), `create_index` admite varios y
  rechaza duplicar la misma columna, el mantenimiento DML/JOIN/planner itera
  todos ellos y el catálogo persiste en las versiones v3/v4 con lectura
  retrocompatible de las bases v1/v2 de un solo índice (marcador `u8`).
- **SPEC-0105** (Ola 7): `rollback` en modo cifrado — al ser el WAL la única
  fuente de verdad (SPEC-0013), el rollback aborta la transacción, vacía el
  buffer pool y **reaplica los commit records con la clave de apertura**
  (`replay`, el mismo camino que la reapertura): el estado vuelve byte a byte
  al último commit **sin tocar `.data` ni `.wal`**; las páginas creadas sin
  commit no están en el WAL y dejan de existir, y los índices en memoria
  (primario + HNSW/CSR/FTS) se reconstruyen desde el heap. Retira el límite
  «rollback no soportado en cifrado» de `docs/MVP.md` (su AC de SPEC-0027
  queda superseded) y lo añade al guard de coherencia del MVP.
- **SPEC-0106** (Ola 8): pool acotado en modo cifrado — `open` deja de
  precargar el WAL al pool y construye un índice *overlay*
  `page_id → (lsn, offset)` a partir de los commit records; `commit` marca las
  páginas confirmadas limpias (víctimas LRU-K válidas) y `read_page` resuelve
  en tres vías (pool → overlay → `.data`) con un *seek* O(1) al record
  (NF-0106-01). `rollback` descarta solo las sucias sin `replay()` preservando
  la semántica de último estado confirmado. Resultado: una base cifrada mayor
  que el pool abre y barre completa (AC-0106-01/02) y `BufferPoolFull` queda
  reservado al dirty sin confirmar (AC-0106-07). Retira el límite «pool
  dimensionado en cifrado» de `docs/MVP.md` y lo sustituye por el honesto:
  WAL sin checkpoint en cifrado.
- **SPEC-0107** (Ola 8): `UPSERT` (`INSERT ... ON CONFLICT (cols) DO NOTHING |
  DO UPDATE SET col = literal | excluded.col`) con `RETURNING`. Sin keywords
  nuevos (`ON`/`CONFLICT`/`DO`/`NOTHING` son identificadores contextuales); la
  ambigüedad (>1 coincidente) falla de forma atómica con `TypeMismatch` y
  ninguna fila queda aplicada (NF-0107-03). `DO NOTHING` no reporta la fila en
  conflicto en `RETURNING`. Retira `UPSERT` del límite «DML sin UPSERT/MERGE»
  de `docs/MVP.md` (queda solo `MERGE`, fuera de alcance). 9 AC, gate de
  mutación pendiente.
- **SPEC-0098** (Ola 7): robustez del gate de mutación — `mutation_diff_gate.py`
  puntúa los dos esquemas de `outcomes.json` (dict legacy y cadena de
  cargo-mutants v25+) y mantiene el fallo ruidoso ante estados desconocidos;
  corregido tras detectar que la última versión de cargo-mutants dejaba el gate
  en **PASS silencioso** (0 mutantes). La corrida adversarial de SPEC-0096 pasó
  a puntuar **MS_diff = 100 %** (7/7).

### Retrospectiva

- Roadmap §2.6: ritual de **retrospectiva de frontera** formalizado — se
  ejecuta cada 3 specs/refactors (cadencia mínima) con gatillos adelantados
  (técnica nueva, cambio de ADR, dolor técnico) y salida acotada (veredictos
  sobre §3, specs/ADRs/SLOs encaminados, registro aquí).
- Primera edición (ciclo SPEC-0060/0061/0062 + SSOT): auditoría de frontera con
  3 especialistas → 25+ hallazgos priorizados (P1: filas de trazabilidad §7.5
  falsas, desviaciones SSOT Lance/redb/Candle sin ADR, T3 crash-recovery sin
  job, `verification.md`/README desactualizados).
- **P0 ejecutado del lote**: roadmap §7.5 con tests reales (+nota cov de
  referencia); ADR-014/015/016 (PagedFile/B+tree/embeddings propios) con
  ADR-001/002/003/005 actualizados; §0/§1.4/§3/§4.2/§4.3/§4.4 alineados con la
  realidad del workspace; comentario `ci.yml` corregido (crash-tests viven en
  T1); `verification.md` (contract, benches real, tabla jobs, 62 specs/279
  AC/555 tests); README (555 tests, feature `datafusion` opcional); CHANGELOG
  (SPEC-0061, 62 specs, typo). SPEC-0063 `hybrid_retrieval` aprobada e
  **implementada** en este ciclo (RRF + re-scoring overlap, API aditiva).
- Segunda edición (ciclo SPEC-0063..0068): **las 5 líneas futuras restantes
  implementadas** — gates de ingesta + registry persistible, caché semántico +
  coste por query, audit + RBAC, pipeline de blobs y servidor MCP stdio (crate
  nuevo `ruscadb-mcp`). Veredictos: RRF/MaxSim en producción (reranker ONNX
  real queda opcional); auditoría y caché en memoria (persistencia futura);
  MCP por stdio preserva la identidad «sin red».
- Tercera edición (ciclo SPEC-0069..0071): auditoría retrospectiva de los
  módulos nuevos con **5 hallazgos P1 reales** — caché sin invalidación, clave
  de caché incompleta (tabla/k/WHERE), `insert_many` evadiendo RBAC/gates,
  `delete` sin RBAC y MCP ejecutando escrituras — más 10 P2/P3 (doble extensión
  del registry, coseno truncando dimensiones, notificaciones JSON-RPC,
  scores híbridos mezclados). Los tres P1/P2 corregidos con TDD (RED por
  aserción) en SPEC-0069..0071; quedan como líneas futuras: reranker ONNX real,
  persistencia de caché/audit, overflow pages del heap y tools MCP de
  escritura.
- Cuarta edición (ciclo SPEC-0072..0075): **las 4 líneas futuras restantes
  implementadas** con técnicas de frontera — late-interaction con hash
  embeddings (reranker real sin runtime externo), audit persistente con CRC,
  overflow pages del heap (y el bug de asignador que el test descubrió en
  `heap_update`), y MCP con escritura opt-in + resources. Cierra el roadmap
  §Estado: no quedan líneas futuras con spec pendiente.
- Quinta edición (ciclo SPEC-0087/0088 + análisis por flujos de trabajo):
  revisión con **3 especialistas en paralelo** (guardian/devops/architect)
  de todos los flujos del repo → hallazgos P0/P1 priorizados. **Aplicados**:
  `check_ci_config.py` y `cargo xtask contract` cableados al job de
  arquitectura de CI (D1/D2), `specs/_template.md` con placeholders seguros
  para trace (D7), mapa de crates de AGENTS.md con los 6 crates faltantes +
  `xtask contract` en el gate local (D8), MSRV unificado a **1.89** en
  README/CONTRIBUTING y en `ruscadb-mcp`, el único crate que seguía en 1.85
  (D9). **Cerradas las Olas 0–4: 13/13 specs, 386 AC trazados.** Pendientes
  como líneas futuras: automatizar releases/tags, branch-coverage en el
  gate, job MSRV en CI, code review multi-agente cableado y gate RED-first
  (roadmap §Estado «Líneas futuras»).
- Sexta edición (Ola 5, flujos P0): **automatización de releases + job MSRV
  implementados** (SPEC-0089/SPEC-0090), cerrando dos de los P0 de proceso del
  análisis 2026-10-13. Quedan como líneas futuras: branch-coverage explícito en
  el gate (el gate ya mide BRDA con `--min-branch`, pero sin job dedicado),
  code review multi-agente cableado (FF-11), gate RED-first con harness y la
  retro T2-LLM-judge programada.

### Changed

- RQL ampliado de forma incremental: `SELECT`/`WHERE`/`LIMIT` (SPEC-0005) →
  extensiones `KNN`/`TRAVERSE`/`EXPLAIN` (SPEC-0015) → `ORDER BY` (SPEC-0036) →
  `GROUP BY` + agregados (SPEC-0040) → DML y operadores de documento
  (SPEC-0043/0044) →   `GROUP BY` multi-clave + `HAVING` (SPEC-0051) →
  `INNER JOIN` por PK (SPEC-0052). La fachada también expone el planner de
  límites (SPEC-0054) y el módulo time-series `ts_api` (SPEC-0057).
- La fachada `ruscadb` integra el blob store y su GC con el barrier R7
  (SPEC-0038) y el iFVS en el executor del `KNN` con `WHERE` (SPEC-0048).

### Fixed

- Sin correcciones publicadas todavía.

## [0.1.1] - 2026-12-16

### Added

- 24 specs de paridad SPEC-0229..0252 (84 ACs): checkpoint cifrado, spill,
  writers concurrentes, WAL compartido, distribucion/release, benchmarks
  macro, persistencia incremental de indices, executor vectorizado
  (`ruscadb-exec`), completitud SQL, async I/O, DiskANN/IVF-HNSW, runtime IA,
  HTAP columnar, OTLP, CDC/replica, IVM/LIVE SELECT, DST, GQL/WCOJ, bindings,
  docs EN, gobernanza, cadena de suministro, KMS cloud y ATTACH/branching.
- `Database::checkpoint()` (SPEC-0228) y `cargo xtask how` (SPEC-0227).
## [0.1.0] - no publicado

Primera línea base del workspace. **Aún no publicada**: los crates internos
declaran `publish = false` y la API pública puede cambiar sin previo aviso. Las
fases F0–F6 y las specs SPEC-0001..0050 están implementadas y trazadas por
`cargo xtask trace`.
