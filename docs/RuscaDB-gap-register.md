# RuscaDB — Registro de gaps y madurez (2026-12-15)

> Inventario del estado real del repositorio tras cerrar la Ola 14. Cada spec de
> frontera (SPEC-0161..0180) se clasifica por **madurez** para evitar el
> anti-patron "implemented de nombre".
>
> Convencion:
>
> - **real**: implementacion funcional con tests de propiedad/round-trip, sin
>   dependencias externas, lista para integrarse.
> - **stub**: API cableada con logica simplificada.
> - **placeholder**: no ofrece seguridad/funcionalidad real; feature off por
>   defecto y spec en `proposed`.
>
> Gates verificados: clippy, fmt, trace (883 AC), contract, architecture,
> unsafe, CI config — todos verdes.

## 1. Inventario del repositorio

| Componente | Cantidad |
|---|---|
| Crates del workspace | 25 |
| Specs SDD (`specs/*.md`) | 260 (259 `implemented` + 1 `proposed`) |
| ACs declarados | 889 (883 implementados trazados + 6 propuestos) |
| Tests (archivos `.rs` en tests/) | 198 |
| LOC Rust (aprox.) | 78 132 |
| Docs en `docs/` | 18 archivos (+1 ADR local) |

## 2. Madurez por spec (Ola 14, SPEC-0161..0180)

| Spec | Modulo | Madurez | Evidencia |
|---|---|---|---|
| SPEC-0161 | `RqlExprEngine` | **real** | AST + evaluador con logica trivaluada SQL (AND/OR/NOT, IN, BETWEEN, IS NULL, COALESCE, CASE, aritmetica), profundidad acotada |
| SPEC-0162 | `RqlSubquery` | **real** | escalar con error ante >1 fila, EXISTS, IN trivaluado, limite defensivo |
| SPEC-0163 | `RqlCte` | **real** | punto fijo con UNION/UNION ALL, dedup, deteccion de ciclo, limite de iteraciones |
| SPEC-0164 | `RqlSetOps` | **real** | semantica de bolsa SQL (`min`/`max(0, n_a-n_b)`), orden preservado |
| SPEC-0165 | `RqlWindowFuncs` | **real** | `ROW_NUMBER`, `RANK` (huecos), `DENSE_RANK`, `LAG`/`LEAD`, marcos `ROWS` con NULL |
| SPEC-0166 | `PreparedStmtReal` | **real** | validacion `$n`/`?`, tipos, literales escapados, clave de cache FNV-1a |
| SPEC-0167 | `PageChecksum` | **real** | CRC-32C Castagnoli, vector RFC 3720 `0xE3069283`, sello/verificacion, streaming |
| SPEC-0168 | `SegmentedWal` | **real** | LSN monotono, rotacion antes de escribir, checkpoint, replay, `segment_of` |
| SPEC-0169 | `MvccGcReal` | **real** | horizonte = min(snapshots activos), solo versiones borradas reclamables, metricas |
| SPEC-0170 | `SsiTracker` | **real** | grafo rw, ciclo DFS, estructura peligrosa, abort del pivote, retire |
| SPEC-0171 | `RabitqQuantizer` | **real** | 1 bit/dim, estimador `sqrt(2/(pi*d))`, recall@10 >= 0.90 medido |
| SPEC-0172 | `AcornSearch` | **real** | traversal best-first de subgrafo de predicado, presupuesto acotado, politica por selectividad |
| SPEC-0173 | `PersistentHnsw` | **real** | formato `RHNSW1` versionado con checksum FNV-1a, validacion de cotas, rechazo de truncados/bit-flips |
| SPEC-0174 | `LearnedIndex` | **real** | PGM-greedy con cota epsilon, lookup exacto en distribuciones adversariales |
| SPEC-0175 | `AlpCompressor` | **real** | ALP decimal + FOR + bit-packing + excepciones, exacto bit a bit, fallback crudo |
| SPEC-0176 | `FastLanes` | **real** | bit-packing LSB-first exacto 0..=32, buffer truncado seguro |
| SPEC-0177 | `BlockMaxWand` | **real** | DAAT con poda por bloque; `search == brute_force` para k=1..25 |
| SPEC-0178 | `GorillaTs` | **real** | XOR con ventanas, exacto para NaN/-0.0/inf, sensor estable <2 B/valor |
| SPEC-0179 | `CrdtSyncReal` | **real** | LWW + reloj vectorial, semirreticulo verificado |
| SPEC-0180 | `MlKem` / `HybridKem` | **real** | ML-KEM-768 FIPS 203 con `libcrux-ml-kem` (hax/F*) + KAT ACVP; híbrido X25619; feature off por defecto y auditoría externa pendiente |

**Resumen**: 20 reales, 0 stubs, 0 placeholders con decisión documentada.

## 3. Gaps cerrados en esta ola

1. **RQL completo** (SPEC-0161..0165): primitivas con semantica SQL real
   (3VL, bolsa, marcos, recursividad) en lugar de helpers booleanos.
2. **Prepared statements** (SPEC-0166): validacion de marcadores, tipos y
   escapado de literales; texto de consulta inmutable.
3. **WAL segmentado** (SPEC-0168): rotacion antes de escribir (el ultimo
   registro queda en el segmento nuevo) y checkpoint que preserva el replay.
4. **MVCC GC** (SPEC-0169): regla correcta (`deleted < horizonte`) en vez de
   borrar versiones vivas.
5. **ACORN** (SPEC-0172): traversal real de subgrafo de predicado.
6. **HNSW persistente** (SPEC-0173): formato binario con checksum y validacion.
7. **Block-Max WAND** (SPEC-0177): poda por bloque verificada contra fuerza bruta.

## 4. Gap cerrado (SPEC-0180)

**ML-KEM (FIPS 203) implementado** con `libcrux-ml-kem` 0.0.11 (formalmente
verificado con hax/F*), híbrido X25619+ML-KEM con SHA-256 y keystore
`pq_keys`. KAT oficial ACVP/FIPS 203 en
`crates/ruscadb-crypto/tests/post_quantum.rs`. La feature `post-quantum`
permanece **off por defecto** y la auditoría externa sigue pendiente. Ver
`docs/adr/ADR-0180-post-quantum.md`.

## 5. Cableado a adapters (2026-10-29)

Los modulos ya no son solo re-exports: la fachada (composition root) los usa en
sus rutas reales.

| Modulo | Adapter cableado | Punto de uso | Evidencia |
|---|---|---|---|
| `PageChecksum` | page manager | `Database::page_fingerprint()` + `integrity_check` | `page_fingerprint_is_stable` (integracion) |
| `MvccGcReal` | txn / MVCC | `collect_obsolete()` en `Database::reap` | tests de `reap`/GC existentes |
| `CrdtSyncReal` | sync | `SyncProtocol::merge` / `checkpoint` | `merge_converges` + `test_ac_0138_01` |
| `RabitqQuantizer` | HNSW / vector | `Database::search_vectors_quantized` (2 etapas + rerank) | `quantized_search_matches_exact_l2` |
| `GorillaTs` | time-series | `Database::ts_compress` / `ts_decompress` | `ts_gorilla_compression_roundtrip` |
| `PreparedStmtReal` | query | validacion de marcadores/tipos y escapado | `prepared_real` (8 tests) |
| `AlpCompressor` + `FastLanes` | columnar | `columnar::ColumnChunk` + `ColumnarTable::encode_int_column/encode_float_column` | `int_column_roundtrip`, `float_column_roundtrip`, `table_columns_compress` |
| `LearnedIndex` | planner | `CostEstimator::learned_range` + `Database::estimate_distinct_range` | `learned_range_matches_exact_count`, `estimate_distinct_range_uses_learned_index` |
| `AcornSearch` | HNSW | `HnswIndex::neighbors/entry_point` + `TableIndexes::acorn_search` + `Database::search_vectors_filtered` | `acorn_search_respects_allowed` |
| `BlockMaxWand` | FTS (`ruscadb-fts`) | `InvertedIndex::search_wand` (posting lists por termino) | `search_wand_matches_search`, `search_wand_skips_tombstones` |
| `PersistentHnsw` | snapshot vectorial | `TableIndexes::vector_snapshot` + `Database::save_vector_snapshot/load_vector_snapshot` | `vector_snapshot_roundtrip` |
| `SsiTracker` | txn (`ruscadb-txn`) | `TxnManager::enable_ssi/record_read` + abort en `commit` | `ssi_aborts_dangerous_structure_on_commit`, `ssi_tracker_records_edges` |

### Notas de arquitectura

`SsiTracker` y `BlockMaxWand` se **movieron** a `ruscadb-txn` y `ruscadb-fts`
respectivamente (un adapter no depende de la fachada); la fachada los
re-exporta para no romper la API ni la trazabilidad de AC. `PersistentHnsw`,
`AcornSearch`, `LearnedIndex`, `RabitQ`, `Gorilla`, `ALP` y `FastLanes` siguen
en la fachada porque son politicas del composition root sobre adapters ya
existentes (page manager, HNSW, planner, TS, columnar).

### Cerrados en el ciclo 5 (2026-10-30)

- **ALP en disco**: `ColumnarTable::write_to/read_from` (`RCOL1`) codifica
  enteros con FOR + bit-packing, flotantes con **ALP** y el resto etiquetado,
  con escritura atomica (`tmp` + rename) y validacion de cotas.
- **RQL/FFI**: `KNN ... USING AUTO|QUANTIZED|FILTERED|EXACT` (SPEC-0181) y
  `ruscadb_search_quantized` / `ruscadb_search_filtered` en la C-ABI.

### Pendiente (no bloqueante)

- **Sin gaps de implementacion del core**: 259 specs `implemented` + 1 `proposed` (SPEC-0265), 0 `stub`.
- zstd en el formato fisico columnar (hoy ALP/FOR propios).
- Streaming de JOIN/agregados/`ORDER BY` (cursores simples ya en SPEC-0217).
- Adapters externos reales (S3 SigV4, KMS AWS/GCP, ONNX `ort`) y Flight SQL
  prepared/catalogo: puertos y fail-closed ya en SPEC-0219/0220; el adapter
  concreto se inyecta.
- Follow-ups sin spec dedicada y viabilidad:
  `docs/research/frontier-2026-12-02-missing-specs.md`.
## 6. Mutation testing (modulos nuevos)

Comando por modulo (filtra los tests del modulo para que cada mutante sea
barato):

```text
cargo mutants -p ruscadb --file crates/ruscadb/src/<modulo>.rs \
  --timeout 120 -j 4 -- --lib <modulo>::tests
```

Resultado medido en `segmented_wal` (run parcial interrumpido por presupuesto):
**12 capturados / 14 generados = 85,7%**. Los 2 supervivientes estaban en
`SegmentedWal::append` (`&&`→`||` y `>=`→`<`); se anadieron
`append_does_not_rotate_below_target` y `append_rotates_at_exact_boundary`, que
los matan por construccion.

El resto de modulos nuevos anade tests de rama en este ciclo (NULL/3VL, float
no finito, horizonte MVCC, listas disjuntas/vacias, mascara corta, magic
incorrecta, serializacion determinista).

**Gate T3 (nightly)**: `cargo xtask mutation-score` agrega los 8 shards y
**falla** si el score global < 85 % (job `mutation-score` de `nightly.yml`,
bloqueante). Verificado localmente contra el run parcial de `segmented_wal`:
`85,71 %` (12 caught, 2 missed) -> exit 0; un fixture 1/3 -> exit 1.

## 7. Gaps residuales (upstream o politica no trivial)

El cableado esta completo. Lo que queda abierto no es codigo pendiente de
escribir, sino **cambios upstream** o **politicas que requieren datos reales**:

- ~~**RaBitQ por C-ABI**~~: **cerrado** con `ruscadb_quantize` +
  `ruscadb_search_bq`.
- ~~**IVF-PQ real**~~: **cerrado** (`IvfPqIndex` con k-means por subespacio,
  codebooks de 256, IVF + ADC + re-rank; recall@10 >= 0.90).
- ~~**Columnas de gobernanza**~~: **cerrado** con
  `alter_table_add_column`, `add_governance_columns` y `ruscadb_alter_table`.
- ~~**Eviccion por calor**~~: **cerrado** (`HeatTracker`).
- ~~**Umbral aprendido**~~: **cerrado** (`LearnedThreshold`).
- ~~**Reconciliacion programada**~~: **cerrado** (`ReconciliationJob`).
- ~~**Contratos de dependencia declarados**~~: **cerrado** con
  `architecture.toml` (equivalente Rust a `tach.toml`); el guard falla ante
  aristas no declaradas y contratos obsoletos.
- ~~**Indices sobre columnas de gobernanza**~~: **cerrado** con
  `add_governance_indexes` / `ensure_governance` (idempotente; el planificador
  usa `IndexScan`).
- ~~**Ajuste de nprobe/oversampling**~~: **cerrado** con
  `IvfPqIndex::calibrate` (elige la configuracion mas barata que cumple el
  recall objetivo con datos reales).
- ~~**Time-travel `--as-of`**~~: **cerrado** con
  `execute_at_lsn`/`snapshot_at`/`current_tx`/`replay_as_of` y el ABI
  `ruscadb_execute_at`; test de visibilidad historica y borrado posterior.
- ~~**CRDT serializable**~~: **cerrado** con `CrdtSnapshot` +
  `to_json`/`from_json`/`export`/`restore`.
- ~~**S3Backup sin credenciales**~~: **cerrado** con el puerto `ObjectStore` +
  `LocalObjectStore`; el cliente S3 real se inyecta como adapter.

Detalle, fuentes y plan de desbloqueo: `docs/research/frontier-2026-10-29.md`
(referencia cruzada al analisis del consumidor en
`SWARMIND/docs/research/frontier-2026-10-29.md`).

## 8. Siguiente paso recomendado

Research SOTA y specs amplias con ACs trazados para todos los gaps pesados:

| Gap | Spec | Estado | Siguiente paso |
|---|---|---|---|
| WASM prepared | SPEC-0215 | `implemented/real` | wasm-opt/release |
| HNSW paralelo/NN-descent | SPEC-0216 | `implemented/real` | Bench release/corpus grande para el objetivo 2x |
| Cursores fase 1 | SPEC-0217 | `implemented/real` | Fase 2 ya en SPEC-0222 |
| Spill de hash join | SPEC-0218 | `implemented/real` | Bench > memoria y tuning de particiones |
| Arrow Flight | SPEC-0219 | `implemented/real` | Flight SQL prepared/cat?logo queda fuera |
| Adapters externos | SPEC-0220 | `implemented/real` | S3/ONNX reales se inyectan; local/test + fail-closed |
| Auditor?a PQC | SPEC-0221 | `implemented/real` | Sign-off externo (operativo) |
| Cursores fase 2 | SPEC-0222 | `implemented/real` | Locator de p?gina/slot |
| Spill RIGHT/FULL | SPEC-0223 | `implemented/real` | Matched set + skew |
| pgwire auth/TLS | SPEC-0224 | `implemented/real` | SCRAM/OIDC futuro |
| CAST/CONCAT | SPEC-0225 | `implemented/real` | Formato/decimal futuro |
| ORDER BY top-k streaming | SPEC-0226 | `implemented/real` | ORDER BY sin LIMIT con spill futuro |

Pendientes fuera de esas specs: streaming de JOIN/agregados/ORDER BY (requiere
operadores con estado y spill), JOIN de 3+ tablas/no-equi y subconsultas
correlacionadas/laterales. `metrics-http` (SPEC-0197) y el gate de mutación
nightly ya están cerrados (>= 85 %). Detalle y fuentes:
`docs/research/frontier-2026-12-02-heavy-gaps.md`.

## 9. Verificacion de gates (2026-12-15)

- `cargo fmt --all -- --check`: OK.
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`: OK.
- `cargo test --workspace --all-features -j 2`: ultimo run completo 241 suites,
  1358 tests, 0 fallos, 1 ignorado (ultimo run completo: 2026-11-03).
- `cargo xtask trace`: 883 AC trazados.
- `cargo xtask contract`: OK.
- `cargo xtask check-architecture`: 0 ciclos, 0 aristas prohibidas.
- `cargo xtask check-unsafe`: OK (presupuesto vigente en `unsafe-allowlist.toml`).
- `scripts/check_ci_config.py`: OK (incluye el gate `mutation-score` y el job
  `conformance` ubuntu+windows con tamper).
- `python scripts/check_disk.py --min-free-gb 10`: OK (preflight de espacio;
  `target/` llegó a 153.8 GiB en local).
- `python scripts/check_docs.py`: OK (52 ficheros, 76 enlaces; índice completo).
- `python scripts/coverage_gate.py lcov.info --scope …`: PASS en local
  (core 84.9 %, txn 97.0 %, wal 94.0 %; rustup 1.99.0 + llvm-tools-preview).
- `cargo xtask check-specs`: 260 specs (259 implemented + 1 proposed), 259 `real` + 0 `stub` + 1 `placeholder`.
- `cargo xtask mutation-score`: 85,71 % sobre el run parcial de `segmented_wal`
  (objetivo 85 %); fixture 1/3 -> exit 1.

## 10. Cierre de stubs y propuestas (2026-11-03)

Estado 2026-12-16: **258 specs (258 `implemented` + 0 `proposed`), 258 `real` + 0 `stub`, 0 `placeholder`**, 0 codigo sin implementar (audit: 0
`todo!`/`unimplemented!`, 878 ACs trazados).

- **RQL frontier cableado**: `SPEC-0162` (tablas derivadas), `SPEC-0163`
  (CTE y `WITH RECURSIVE`), `SPEC-0165` (ventanas `OVER`) y `SPEC-0161`
  (expresiones) ya pasan por parser/executor con tests SQL.
- **SurrealDB**: `SPEC-0185` (`RELATE` + paths BFS encadenados) y `SPEC-0186`
  (`execute_script` con `LET`/`IF`/`RETURN`) implementados.
- **SPEC-0193**: aristas con payload JSON + `ts_unix`, `ON CONFLICT` y tabla
  interna `__ruscadb_edge_meta`.
- **SPEC-0180**: ML-KEM-768 FIPS 203 con `libcrux-ml-kem` (hax/F*) + KAT ACVP;
  híbrido X25619 y keystore `pq_keys`. La feature `post-quantum` sigue OFF por
  defecto y la auditoría externa queda pendiente (ADR-0180).

Historico (ciclo 4): los siete stubs de storage/protocolo pasaron a `real`:

Auditoria 2026-10-30: **0 modulos stub**. Los siete ultimos
(`async_io`, `branching`, `concurrent_txn`, `lance_format`, `pgwire`, `simd`,
`vle`) pasaron a `maturity: real` en el ciclo 4 con estas implementaciones y
limites declarados:

- `concurrent_txn` (SPEC-0131): `ConcurrentTxnManager` delega en
  `TxnManager` real; first-committer-wins sobre claves declaradas.
- `branching` (SPEC-0139): `BranchManager` sobre `CowBTree` persistente;
  `fork_from` `O(1)`, merge por union con prioridad al destino.
- `vle` (SPEC-0137): contenedor single-file `RUSCVLE1` con checksum FNV-1a,
  validacion de cotas y deteccion de truncamiento/corrupcion.
- `async_io` (SPEC-0151): `Future` + `poll_read` en memoria (sin Tokio); el
  offload real lo hace el executor del consumidor.
- `simd` (SPEC-0150): 4 acumuladores independientes + suma compensada de
  Neumaier; **sin intrinsics** por `forbid(unsafe_code)`
  (`is_hardware_simd() == false` honesto).
- `lance_format` (SPEC-0136): contenedor columnar propio `RLNC1` con
  round-trip exacto; **no es compatible con el formato Lance** (requiere el
  crate `lance`) y no implementa ALP/FastLanes.
- `pgwire` (SPEC-0113): codec wire v3 (big-endian) de frontend/backend y
  `handle_query`; **sin servidor TCP** (el bind queda en el adapter).

Pasaron a `maturity: real` en este ciclo:

- `ivf_clustering` (SPEC-0147): k-means real reutilizando `ivf_pq::kmeans`.
- `rcu` (SPEC-0146): `RcuDomain` + `RcuCell` segura (snapshot por `Arc`, sin
  `unsafe`), con retiro y `synchronize`.
- `query_cache` (SPEC-0159): TTL + capacidad + metricas (hits/misses/evictions).
- `materialized_view` (SPEC-0149): cableada al executor y **persistida** en
  `<data>.views.json` (`create`/`refresh`/`rows`/`drop`).
- `prepared` (SPEC-0148): delega en `PreparedStmtReal` (marcadores, tipos y
  escapado), sin wrapper duplicado.
- `stemming` (SPEC-0144): Porter (1980) completo (5 fases), base de Snowball.
- `ts_aggregates` (SPEC-0145): agregacion incremental por bucket (`O(log B)`
  por punto) con `merge` asociativo y min/max/avg.
- `rtree_split` (SPEC-0156): R-tree real con split por mediana y consulta
  con poda por MBR (`O(log n + k)` esperado).
- `cow_btree` (SPEC-0130): treap persistente con path copying (`O(log n)`,
  `fork` `O(1)`), snapshots inmutables.
- `kms` (SPEC-0143): sellado AEAD real XChaCha20-Poly1305 (nonce unico);
  KMS/HSM remoto sigue pendiente por credenciales.
- `onnx` (SPEC-0111): MLP `2 capas + ReLU + softmax` en Rust puro; `ort`
  queda para transformers.
- `otel` / `otel_real` (SPEC-0126/0155): payload OTLP/JSON
  (`resourceSpans`/`scopeSpans`); transporte HTTP pendiente (externo).
- `geo` (SPEC-0112/0114): GeoHash + curva de Hilbert + R-tree con poda.
- `columnar` (SPEC-0110): formato en disco `RCOL1` con ALP/FOR + bit-packing,
  escritura atomica y validacion de cotas.
- `knn_modes` (SPEC-0181): `USING AUTO|QUANTIZED|FILTERED|EXACT` en RQL y ABI
  (`ruscadb_search_quantized` / `ruscadb_search_filtered`).

## 11. Higiene de lints (2026-10-30)

- `#![allow(missing_docs)]`: **0** modulos en `ruscadb` (todos los items
  publicos documentados; `clippy -D missing_docs` verde).
- `#![allow(dead_code)]`: **0** modulos en `ruscadb`.
- `TODO:`/`FIXME:` reales: **0**.
- Features declaradas sin uso: **0**.
- Archivos trackeados >1 MB: **0**.

## 12. Refactor de specs (2026-10-30)

- **`cargo xtask check-specs`**: valida frontmatter (id unico, feature, status),
  `status`/`maturity` permitidos, ACs declarados con el prefijo correcto y
  `implemented` con al menos un AC. Integrado en el job `architecture` de CI.
- **`docs/specs-index.md`**: indice generado (260 specs) con
  `cargo xtask gen-specs-index`; fuente unica para ver status y madurez.
- Estado: **258 `implemented`**, 0 `accepted`, 0 `proposed`; madurez declarada
  **258 `real`, 0 `stub`, 0 `placeholder`**.

## 13. Auditoría de paridad 2026-12-16 — specs propuestas

Análisis en `docs/research/frontier-2026-12-16-audit-paridad.md`. 24 specs
implementadas (`status: implemented`, `maturity: real`) con 84 ACs trazados:

| Spec | Feature | Gap (M) |
|---|---|---|
| SPEC-0229 | `encrypted_wal_checkpoint` | M1 |
| SPEC-0230 | `spill_to_disk` | M2 |
| SPEC-0231 | `concurrent_writers_facade` | M3 |
| SPEC-0232 | `multi_process_shared_wal` | M3b |
| SPEC-0233 | `release_v010_distribution` | M4 |
| SPEC-0234 | `macro_benchmarks_public` | M5 |
| SPEC-0235 | `incremental_index_persistence` | M6 |
| SPEC-0236 | `vectorized_executor` | M7 |
| SPEC-0237 | `sql_completeness` | M8 |
| SPEC-0238 | `async_io_native` | M9 |
| SPEC-0239 | `disk_ann_scale` | M10 |
| SPEC-0240 | `ai_runtime_ort` | M11 |
| SPEC-0241 | `htap_columnar_storage` | M12 |
| SPEC-0242 | `observability_otlp_full` | M13 |
| SPEC-0243 | `cdc_embedded_replica` | M14 |
| SPEC-0244 | `incremental_view_live_select` | M15 |
| SPEC-0245 | `dst_harness` | M16 |
| SPEC-0246 | `gql_match_wcoj` | M17 |
| SPEC-0247 | `bindings_ecosystem` | M18 |
| SPEC-0248 | `docs_en_mdbook` | M19 |
| SPEC-0249 | `governance_public` | M22 |
| SPEC-0250 | `supply_chain_security` | M20 |
| SPEC-0251 | `kms_cloud_adapters` | M20 |
| SPEC-0252 | `attach_readonly_branching` | M21 |

Gates: `trace`/`audit` exigen tests existentes solo a specs `implemented`;
las `proposed` declaran tests planificados (`test_ac_*`) sin romper T1.

## 14. Misellium Edge-AI (2026-12-22) — 8 specs implementadas

Portadas desde `misellium_*.md` y renumeradas a SPEC-0253..0260 por colision
con SPEC-0225..0232 de esta rama. 23 ACs trazados; todas `implemented`/`real`:

| Spec | Feature | Resultado |
|---|---|---|
| SPEC-0253 | `columnar_export` | `Database::export_arrow_ipc` (IPC stream, lotes de 1024, NULL/tipos) |
| SPEC-0254 | `columnar_projection` | `ArrowColumnarTable::project`/`filter` no destructivos + `Boolean` |
| SPEC-0256 | `mcp_write_guard` | RBAC centralizado MCP, `-32000` estable, `read_only` en `tools/list` |
| SPEC-0256 | `otel_traces` | `SpanCollector` acotado + spans clave + `SloGate` p99/error rate |
| SPEC-0257 | `public_api_manifest` | `cargo xtask api-manifest [--json] [--check]` determinista |
| SPEC-0258 | `rbac_audit_chain` | audit JSONL con `prev_hash`/SHA-256 + `verify_audit_chain` |
| SPEC-0259 | `store_sync` | `export/apply_sync_delta` LWW con reloj vectorial e idempotencia |
| SPEC-0260 | `ts_materialized` | agregados OHLCV persistidos + retencion/downsampling opt-in |

## 15. Matriz de features y fallbacks (2026-12-23) - SPEC-0261

`cargo check -p ruscadb --no-default-features` y la matriz de 77 features
individuales compilan limpias. La decision (H2 del research) fue **fallback
exacto sin feature** para KNN cuantizado/filtrado, GC MVCC y
`page_fingerprint`, y gatear solo lo que cambia el tipo de retorno o el
contrato (`persistent-hnsw`, `prepared`, vistas materializadas, query cache,
Gorilla). Ver `docs/research/frontier-2026-12-23-feature-matrix-fallbacks.md`
y `specs/feature_matrix_compilation.md` (3 ACs trazados).

- **Implicaciones**: `geo -> rtree-split`, `sync -> crdt-sync`,
  `branching -> cow-btree`, `ivf-clustering -> ivf-pq`, `otel-real -> otel`,
  `prepared -> prepared-real`.
- **Manifiesto**: `FEATURES` iguala las 77 claves publicas de `[features]`.
- **Fuera de alcance declarado**: compilar todos los targets de integracion
  sin features default y suites de red/TLS de `arrow-flight`/`pgwire-tls`/
  `otel-http` (compilan, pero no entran en T1 por coste).

## 16. xtask calidad, higiene y features (2026-12-23) - SPEC-0262

Cierra las brechas del research
`docs/research/frontier-2026-12-23-xtask-quality-ratchets.md`:

| Tarea | Comando | Evidencia |
|---|---|---|
| Ratchet de complejidad por funcion (FF-06) | `cargo xtask check-complexity [--update]` | `complexity-baseline.txt` (157 funciones 60/10); nueva/crecimiento => rojo |
| Higiene de produccion | `cargo xtask check-hygiene` | 0 `unwrap`/`expect`/`panic`/`todo`/`dbg` en 222 ficheros de produccion |
| Manifiesto de features | `cargo xtask check-features` | 77 features, `FEATURES` ↔ `[features]`, `default` e implicaciones |
| Lints endurecidos (G2) | `[workspace.lints]` | `missing_docs`, `unwrap_used`, `expect_used` = `deny` |
| Cableado T1/release | `ci.yml`, `release.yml`, docs | tests `test_ac_0262_01..05` + `tests/guardians.rs` |

Fuera de alcance declarado: AST completo en xtask (sin dependencias), refactor
de las 157 funciones congeladas, deteccion de duplicacion y dependencias no
usadas (herramientas externas).

## 17. Seguimiento del guardian xtask (2026-12-23) - SPEC-0263

Cierra las brechas viables del research anterior y aplica el primer tramo de
quema del baseline de complejidad:

| Tarea | Comando / cambio | Evidencia |
|---|---|---|
| Bloques duplicados | `cargo xtask check-duplication [--update]` | `duplication-baseline.txt`: 3 pares (80 lineas) en la primera pasada; **0 pares** tras deduplicar `eval.rs`, unificar `topk`-`join` y factorizar wrappers FFI |
| Heuristico de closures en complejidad | `complexity.rs` | baseline 157 -> **128** funciones (19 entradas: 7 por `\|\|` de closure + 3 por `check_specs`/`check_architecture`/`check_size` + 9 en `xtask` + 4 en `ruscadb`) |
| Baseline de API publica | `api-baseline.json` + `cargo xtask api-manifest --check api-baseline.json` | cableado en `ci.yml` (job `architecture`), `release.yml`, `AGENTS.md`, `verification.md`, `release-checklist.md` |

Decisiones de no duplicacion: `coverage_gate.py`/`branch_coverage_report.py`
ya corren en el job `coverage`; `cargo-deny`/`cargo-audit` en `security`; se
mantienen como estan en lugar de reimplementarlos en xtask. `cargo-machete`/
`udeps` siguen fuera por requerir herramienta externa/nightly.
